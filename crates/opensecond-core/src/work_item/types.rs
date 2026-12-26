// License: PolyForm-Noncommercial-1.0.0

//! Pure domain types for work-item lifecycle states, Definition-of-Done (`DoD`) checks,
//! verified evidence records, assignments, relations, events, and refusal reasons.

use std::fmt;

use crate::task::Status as LegacyStatus;

/// Canonical 6-state lifecycle for a work item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum WorkStatus {
    /// Untriaged intake item held off the default 4-column board.
    Backlog,
    /// Triaged and ready to start.
    Todo,
    /// Actively being worked on.
    Working,
    /// Work submitted or halted awaiting review, CI, PR merge, or acceptance.
    InReview,
    /// Completed through verified `DoD` checks or an authorized manual close.
    Done,
    /// Dropped, duplicate, or explicitly stopped item.
    Canceled,
}

impl WorkStatus {
    /// All 6 lifecycle states in canonical order.
    pub const ALL: [Self; 6] = [
        Self::Backlog,
        Self::Todo,
        Self::Working,
        Self::InReview,
        Self::Done,
        Self::Canceled,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Backlog => "backlog",
            Self::Todo => "todo",
            Self::Working => "working",
            Self::InReview => "in_review",
            Self::Done => "done",
            Self::Canceled => "canceled",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "backlog" => Some(Self::Backlog),
            "todo" => Some(Self::Todo),
            "working" => Some(Self::Working),
            "in_review" => Some(Self::InReview),
            "done" => Some(Self::Done),
            "canceled" => Some(Self::Canceled),
            _ => None,
        }
    }

    /// Whether this state is terminal (`Done` or `Canceled`).
    #[must_use]
    pub const fn is_terminal(self) -> bool {
        matches!(self, Self::Done | Self::Canceled)
    }

    /// Whether this state is non-terminal (still open).
    #[must_use]
    pub const fn is_active(self) -> bool {
        !self.is_terminal()
    }

    /// Whether this state corresponds to one of the 4 default board columns.
    #[must_use]
    pub const fn is_board_column(self) -> bool {
        matches!(
            self,
            Self::Todo | Self::Working | Self::InReview | Self::Done
        )
    }

    /// Maps the canonical lifecycle state to the legacy 5-state `thread_work.status` column
    /// during cutover.
    ///
    /// Legacy `Waiting` is emitted only when both `needs_you` and `has_decision_or_action` are
    /// true so legacy invariants never fail on a waiting row without an action.
    #[must_use]
    pub const fn legacy_status_for_dual_write(
        self,
        needs_you: bool,
        has_decision_or_action: bool,
    ) -> LegacyStatus {
        match self {
            Self::Backlog | Self::Todo => LegacyStatus::Todo,
            Self::Working | Self::InReview if needs_you && has_decision_or_action => {
                LegacyStatus::Waiting
            }
            Self::Working | Self::InReview => LegacyStatus::Working,
            Self::Done => LegacyStatus::Done,
            Self::Canceled => LegacyStatus::Canceled,
        }
    }

    /// Maps a legacy 5-state status to the canonical 6-state lifecycle.
    ///
    /// Legacy `Waiting` retires into [`Self::InReview`] when a pending `owner_accepted` check
    /// exists, or [`Self::Working`] otherwise, leaving attention state to derived flags.
    #[must_use]
    pub const fn from_legacy_status(
        status: LegacyStatus,
        has_pending_owner_accepted: bool,
    ) -> Self {
        match status {
            LegacyStatus::Todo => Self::Todo,
            LegacyStatus::Waiting if has_pending_owner_accepted => Self::InReview,
            LegacyStatus::Working | LegacyStatus::Waiting => Self::Working,
            LegacyStatus::Done => Self::Done,
            LegacyStatus::Canceled => Self::Canceled,
        }
    }
}

impl fmt::Display for WorkStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Classification separating top-level board issues from internal work items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum WorkKind {
    /// Top-level tracked issue rendered as a board card.
    Issue,
    /// Child deliverable rendered inside a parent issue's finish line.
    Subtask,
    /// Personal checklist item kept off the issues board.
    PersonalTodo,
    /// Review or scan finding rendered inside its parent's finish line.
    Finding,
    /// Runner or system session task kept off the issues board.
    SessionTask,
}

impl WorkKind {
    /// All 5 work kinds in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Issue,
        Self::Subtask,
        Self::PersonalTodo,
        Self::Finding,
        Self::SessionTask,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Issue => "issue",
            Self::Subtask => "subtask",
            Self::PersonalTodo => "personal_todo",
            Self::Finding => "finding",
            Self::SessionTask => "session_task",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "issue" => Some(Self::Issue),
            "subtask" => Some(Self::Subtask),
            "personal_todo" => Some(Self::PersonalTodo),
            "finding" => Some(Self::Finding),
            "session_task" => Some(Self::SessionTask),
            _ => None,
        }
    }

    /// Whether items of this kind appear as top-level board cards.
    #[must_use]
    pub const fn appears_on_board(self) -> bool {
        matches!(self, Self::Issue)
    }

    /// Whether items of this kind render inside a parent item's finish line.
    #[must_use]
    pub const fn renders_in_parent_finish_line(self) -> bool {
        matches!(self, Self::Subtask | Self::Finding)
    }
}

impl fmt::Display for WorkKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a [`WorkStatus::Done`] item reached completion.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ClosureKind {
    /// Closed with all required checks and required children satisfied (green tick).
    Verified,
    /// Closed manually by the lead or human owner when zero required checks existed (grey tick).
    Manual,
}

impl ClosureKind {
    /// Both closure kinds in canonical order.
    pub const ALL: [Self; 2] = [Self::Verified, Self::Manual];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Verified => "verified",
            Self::Manual => "manual",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "verified" => Some(Self::Verified),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }

    /// Whether the closure was backed by verified `DoD` satisfaction.
    #[must_use]
    pub const fn is_verified(self) -> bool {
        matches!(self, Self::Verified)
    }

    /// Whether the closure was a 0-check manual close.
    #[must_use]
    pub const fn is_manual(self) -> bool {
        matches!(self, Self::Manual)
    }
}

impl fmt::Display for ClosureKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Role held by an assigned principal on a work item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum AssignmentRole {
    /// Single directly responsible lead (at most one per item).
    Lead,
    /// Additional contributor helping complete the item.
    Contributor,
    /// Reviewer inspecting work or proof.
    Reviewer,
    /// Approver authorized to sign off on the item.
    Approver,
}

impl AssignmentRole {
    /// All 4 assignment roles in canonical order.
    pub const ALL: [Self; 4] = [
        Self::Lead,
        Self::Contributor,
        Self::Reviewer,
        Self::Approver,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Lead => "lead",
            Self::Contributor => "contributor",
            Self::Reviewer => "reviewer",
            Self::Approver => "approver",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "lead" => Some(Self::Lead),
            "contributor" => Some(Self::Contributor),
            "reviewer" => Some(Self::Reviewer),
            "approver" => Some(Self::Approver),
            _ => None,
        }
    }

    /// Whether this role is the single directly responsible lead.
    #[must_use]
    pub const fn is_lead(self) -> bool {
        matches!(self, Self::Lead)
    }
}

impl fmt::Display for AssignmentRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Principal type stored on a [`WorkAssignment`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum PrincipalKind {
    /// A human owner or collaborator (`agent_id` must be `None`).
    Human,
    /// A configured agent (`agent_id` must be `Some`).
    Agent,
}

impl PrincipalKind {
    /// Both principal kinds in canonical order.
    pub const ALL: [Self; 2] = [Self::Human, Self::Agent];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "human" => Some(Self::Human),
            "agent" => Some(Self::Agent),
            _ => None,
        }
    }
}

impl fmt::Display for PrincipalKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kind of Definition-of-Done check gating [`WorkStatus::Done`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum CheckKind {
    /// Required child work items must finish.
    ChildrenDone,
    /// Bound pull request must be merged by verified external evidence.
    PrMerged,
    /// CI suite on the current head commit must pass with zero failed or pending runs.
    CiGreen,
    /// Human owner must explicitly accept the item.
    OwnerAccepted,
    /// File or link artifact must exist (existence only; not human acceptance or CI proof).
    ArtifactAttached,
    /// Custom check requiring trusted evidence or an audited owner waiver.
    Custom,
}

impl CheckKind {
    /// All 6 check kinds in canonical order.
    pub const ALL: [Self; 6] = [
        Self::ChildrenDone,
        Self::PrMerged,
        Self::CiGreen,
        Self::OwnerAccepted,
        Self::ArtifactAttached,
        Self::Custom,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ChildrenDone => "children_done",
            Self::PrMerged => "pr_merged",
            Self::CiGreen => "ci_green",
            Self::OwnerAccepted => "owner_accepted",
            Self::ArtifactAttached => "artifact_attached",
            Self::Custom => "custom",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "children_done" => Some(Self::ChildrenDone),
            "pr_merged" => Some(Self::PrMerged),
            "ci_green" => Some(Self::CiGreen),
            "owner_accepted" => Some(Self::OwnerAccepted),
            "artifact_attached" => Some(Self::ArtifactAttached),
            "custom" => Some(Self::Custom),
            _ => None,
        }
    }
}

impl fmt::Display for CheckKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Evaluation state of a single [`WorkCheck`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum CheckStatus {
    /// Waiting for qualifying evidence or action.
    Pending,
    /// Satisfied by qualifying evidence.
    Passed,
    /// Explicitly failed by evidence (for example failed CI or reverted PR).
    Failed,
    /// Waived by the human owner with a mandatory non-blank reason.
    Waived,
}

impl CheckStatus {
    /// All 4 check statuses in canonical order.
    pub const ALL: [Self; 4] = [Self::Pending, Self::Passed, Self::Failed, Self::Waived];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Waived => "waived",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pending" => Some(Self::Pending),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "waived" => Some(Self::Waived),
            _ => None,
        }
    }

    /// Whether the status represents satisfaction (`Passed` or `Waived`).
    #[must_use]
    pub const fn is_satisfied(self) -> bool {
        matches!(self, Self::Passed | Self::Waived)
    }
}

impl fmt::Display for CheckStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kind of proof or provenance record attached to a work item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EvidenceKind {
    /// Pull request state observed from a source-control provider.
    Pr,
    /// Aggregated CI check-suite results for a commit SHA.
    CiSuite,
    /// Commit record.
    Commit,
    /// Release build containing the merged commit SHA (post-done news).
    InBuild,
    /// Deployment record containing the merged commit SHA (post-done news).
    Deployed,
    /// Explicit human-owner acceptance record.
    Approval,
    /// Attached file or link existence record.
    Artifact,
}

impl EvidenceKind {
    /// All 7 evidence kinds in canonical order.
    pub const ALL: [Self; 7] = [
        Self::Pr,
        Self::CiSuite,
        Self::Commit,
        Self::InBuild,
        Self::Deployed,
        Self::Approval,
        Self::Artifact,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pr => "pr",
            Self::CiSuite => "ci_suite",
            Self::Commit => "commit",
            Self::InBuild => "in_build",
            Self::Deployed => "deployed",
            Self::Approval => "approval",
            Self::Artifact => "artifact",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "pr" => Some(Self::Pr),
            "ci_suite" => Some(Self::CiSuite),
            "commit" => Some(Self::Commit),
            "in_build" => Some(Self::InBuild),
            "deployed" => Some(Self::Deployed),
            "approval" => Some(Self::Approval),
            "artifact" => Some(Self::Artifact),
            _ => None,
        }
    }
}

impl fmt::Display for EvidenceKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Observed state of a [`WorkEvidence`] record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EvidenceState {
    /// Opened and active (for example an open PR).
    Open,
    /// In progress or waiting to settle.
    Pending,
    /// Succeeded or verified present.
    Passed,
    /// Failed verification.
    Failed,
    /// Merged into the target branch.
    Merged,
    /// Closed without merging.
    Closed,
    /// Previously merged commit or PR was reverted.
    Reverted,
}

impl EvidenceState {
    /// All 7 evidence states in canonical order.
    pub const ALL: [Self; 7] = [
        Self::Open,
        Self::Pending,
        Self::Passed,
        Self::Failed,
        Self::Merged,
        Self::Closed,
        Self::Reverted,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Pending => "pending",
            Self::Passed => "passed",
            Self::Failed => "failed",
            Self::Merged => "merged",
            Self::Closed => "closed",
            Self::Reverted => "reverted",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "open" => Some(Self::Open),
            "pending" => Some(Self::Pending),
            "passed" => Some(Self::Passed),
            "failed" => Some(Self::Failed),
            "merged" => Some(Self::Merged),
            "closed" => Some(Self::Closed),
            "reverted" => Some(Self::Reverted),
            _ => None,
        }
    }
}

impl fmt::Display for EvidenceState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Trust provenance attached to a [`WorkEvidence`] record.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EvidenceTrustLevel {
    /// Verified by an inbound connector plugin from an authoritative external system.
    VerifiedExternal,
    /// Verified from an authenticated human owner action.
    VerifiedHuman,
    /// Observed directly by the server kernel (for example stored file existence).
    KernelObserved,
    /// Unverified claim or placeholder binding; never satisfies any `DoD` check.
    UnverifiedClaim,
}

/// Convenience alias for [`EvidenceTrustLevel`].
pub type TrustLevel = EvidenceTrustLevel;

impl EvidenceTrustLevel {
    /// All 4 trust levels in canonical order.
    pub const ALL: [Self; 4] = [
        Self::VerifiedExternal,
        Self::VerifiedHuman,
        Self::KernelObserved,
        Self::UnverifiedClaim,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VerifiedExternal => "verified_external",
            Self::VerifiedHuman => "verified_human",
            Self::KernelObserved => "kernel_observed",
            Self::UnverifiedClaim => "unverified_claim",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "verified_external" => Some(Self::VerifiedExternal),
            "verified_human" => Some(Self::VerifiedHuman),
            "kernel_observed" => Some(Self::KernelObserved),
            "unverified_claim" => Some(Self::UnverifiedClaim),
            _ => None,
        }
    }
}

impl fmt::Display for EvidenceTrustLevel {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kind of directed relation edge between two work items.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum RelationKind {
    /// Source item blocks target item (`A blocks B` is symmetric to `B depends_on A`).
    Blocks,
    /// Source item starts after target item finishes.
    DependsOn,
    /// Source item is a regression follow-up for a previously completed target item.
    RegressionOf,
    /// Source item duplicates target item.
    Duplicates,
    /// Informational link with no ordering constraint.
    RelatesTo,
}

impl RelationKind {
    /// All 5 relation kinds in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Blocks,
        Self::DependsOn,
        Self::RegressionOf,
        Self::Duplicates,
        Self::RelatesTo,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Blocks => "blocks",
            Self::DependsOn => "depends_on",
            Self::RegressionOf => "regression_of",
            Self::Duplicates => "duplicates",
            Self::RelatesTo => "relates_to",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "blocks" => Some(Self::Blocks),
            "depends_on" => Some(Self::DependsOn),
            "regression_of" => Some(Self::RegressionOf),
            "duplicates" => Some(Self::Duplicates),
            "relates_to" => Some(Self::RelatesTo),
            _ => None,
        }
    }

    /// Whether edges of this kind participate in symmetric DAG acyclicity checks.
    #[must_use]
    pub const fn requires_acyclicity(self) -> bool {
        matches!(self, Self::Blocks | Self::DependsOn)
    }
}

impl fmt::Display for RelationKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Direction of a [`RelationTarget`] relative to the subject work item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum RelationDirection {
    /// Edge originates at the subject (`subject -> target`).
    Outgoing,
    /// Edge terminates at the subject (`target -> subject`).
    Incoming,
}

impl RelationDirection {
    /// Both directions in canonical order.
    pub const ALL: [Self; 2] = [Self::Outgoing, Self::Incoming];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Outgoing => "outgoing",
            Self::Incoming => "incoming",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "outgoing" => Some(Self::Outgoing),
            "incoming" => Some(Self::Incoming),
            _ => None,
        }
    }
}

impl fmt::Display for RelationDirection {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured event kind recorded in the append-only work-item audit log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum WorkEventKind {
    /// Initial creation of the work item.
    Created,
    /// Lifecycle stage change.
    StatusChanged,
    /// Explicit 0-check manual close by the lead or human owner.
    ManualClose,
    /// Pre-ship revert moving an unshipped `Done` item back to `InReview`.
    RevertedBeforeShip,
    /// Follow-up regression item linked to a `Done` item.
    RegressionLinked,
    /// Lead or helper assignment changed.
    AssigneeChanged,
    /// `DoD` check added, updated, or re-evaluated.
    CheckUpdated,
    /// Required check waived by the human owner with a reason.
    CheckWaived,
    /// Human owner explicitly accepted the item.
    OwnerAccepted,
    /// Evidence record observed or updated.
    EvidenceRecorded,
}

impl WorkEventKind {
    /// All 10 event kinds in canonical order.
    pub const ALL: [Self; 10] = [
        Self::Created,
        Self::StatusChanged,
        Self::ManualClose,
        Self::RevertedBeforeShip,
        Self::RegressionLinked,
        Self::AssigneeChanged,
        Self::CheckUpdated,
        Self::CheckWaived,
        Self::OwnerAccepted,
        Self::EvidenceRecorded,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::StatusChanged => "status_changed",
            Self::ManualClose => "manual_close",
            Self::RevertedBeforeShip => "reverted_before_ship",
            Self::RegressionLinked => "regression_linked",
            Self::AssigneeChanged => "assignee_changed",
            Self::CheckUpdated => "check_updated",
            Self::CheckWaived => "check_waived",
            Self::OwnerAccepted => "owner_accepted",
            Self::EvidenceRecorded => "evidence_recorded",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "created" => Some(Self::Created),
            "status_changed" => Some(Self::StatusChanged),
            "manual_close" => Some(Self::ManualClose),
            "reverted_before_ship" => Some(Self::RevertedBeforeShip),
            "regression_linked" => Some(Self::RegressionLinked),
            "assignee_changed" => Some(Self::AssigneeChanged),
            "check_updated" => Some(Self::CheckUpdated),
            "check_waived" => Some(Self::CheckWaived),
            "owner_accepted" => Some(Self::OwnerAccepted),
            "evidence_recorded" => Some(Self::EvidenceRecorded),
            _ => None,
        }
    }
}

impl fmt::Display for WorkEventKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Kind of actor performing a work-item mutation or check satisfaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ActorKind {
    /// Human user.
    Human,
    /// AI agent or worker session.
    Agent,
    /// Inbound connector or plugin.
    Plugin,
    /// Server kernel automation.
    System,
}

impl ActorKind {
    /// All 4 actor kinds in canonical order.
    pub const ALL: [Self; 4] = [Self::Human, Self::Agent, Self::Plugin, Self::System];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Human => "human",
            Self::Agent => "agent",
            Self::Plugin => "plugin",
            Self::System => "system",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "human" => Some(Self::Human),
            "agent" => Some(Self::Agent),
            "plugin" => Some(Self::Plugin),
            "system" => Some(Self::System),
            _ => None,
        }
    }
}

impl fmt::Display for ActorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Merge lifecycle state for pull-request evidence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum MergeState {
    /// Draft pull request not ready for review.
    Draft,
    /// Open pull request awaiting review or readiness checks.
    Open,
    /// CI checks are currently running.
    ChecksRunning,
    /// One or more CI checks failed.
    ChecksFailed,
    /// Approved and ready to merge.
    Approved,
    /// Auto-merge is enabled on the pull request.
    AutoMergeEnabled,
    /// Enqueued in a repository merge queue.
    InMergeQueue,
    /// Merged into the target branch.
    Merged,
    /// Closed without merging.
    Closed,
    /// Reverted after merging.
    Reverted,
}

impl MergeState {
    /// All 10 merge states in canonical order.
    pub const ALL: [Self; 10] = [
        Self::Draft,
        Self::Open,
        Self::ChecksRunning,
        Self::ChecksFailed,
        Self::Approved,
        Self::AutoMergeEnabled,
        Self::InMergeQueue,
        Self::Merged,
        Self::Closed,
        Self::Reverted,
    ];

    /// Canonical snake-case storage and wire identifier.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Draft => "draft",
            Self::Open => "open",
            Self::ChecksRunning => "checks_running",
            Self::ChecksFailed => "checks_failed",
            Self::Approved => "approved",
            Self::AutoMergeEnabled => "auto_merge_enabled",
            Self::InMergeQueue => "in_merge_queue",
            Self::Merged => "merged",
            Self::Closed => "closed",
            Self::Reverted => "reverted",
        }
    }

    /// Parses a canonical snake-case storage or wire identifier.
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "open" => Some(Self::Open),
            "checks_running" => Some(Self::ChecksRunning),
            "checks_failed" => Some(Self::ChecksFailed),
            "approved" => Some(Self::Approved),
            "auto_merge_enabled" => Some(Self::AutoMergeEnabled),
            "in_merge_queue" => Some(Self::InMergeQueue),
            "merged" => Some(Self::Merged),
            "closed" => Some(Self::Closed),
            "reverted" => Some(Self::Reverted),
            _ => None,
        }
    }
}

impl fmt::Display for MergeState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Caller identity and role flags evaluated by transition and `DoD` guards.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct WorkActor {
    /// Actor kind performing the action.
    pub kind: ActorKind,
    /// Optional stable identifier for audit records.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub id: Option<String>,
    /// Whether this actor is an authenticated human owner.
    pub is_human_owner: bool,
    /// Whether this actor holds the `lead` role on the target work item.
    pub is_lead: bool,
}

impl WorkActor {
    /// Constructs an authenticated human owner actor.
    #[must_use]
    pub fn human_owner(id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::Human,
            id: Some(id.into()),
            is_human_owner: true,
            is_lead: false,
        }
    }

    /// Constructs an agent actor, optionally holding the item's `lead` role.
    #[must_use]
    pub fn agent(id: impl Into<String>, is_lead: bool) -> Self {
        Self {
            kind: ActorKind::Agent,
            id: Some(id.into()),
            is_human_owner: false,
            is_lead,
        }
    }

    /// Constructs an inbound connector plugin actor.
    #[must_use]
    pub fn plugin(id: impl Into<String>) -> Self {
        Self {
            kind: ActorKind::Plugin,
            id: Some(id.into()),
            is_human_owner: false,
            is_lead: false,
        }
    }

    /// Constructs a server kernel system actor.
    #[must_use]
    pub const fn system() -> Self {
        Self {
            kind: ActorKind::System,
            id: None,
            is_human_owner: false,
            is_lead: false,
        }
    }

    /// Whether the actor is a verified human owner (required for `owner_accepted` and waivers).
    #[must_use]
    pub const fn is_verified_human_owner(&self) -> bool {
        matches!(self.kind, ActorKind::Human) && self.is_human_owner
    }

    /// Whether the actor may manually close a 0-check item.
    #[must_use]
    pub const fn can_manual_close(&self) -> bool {
        self.is_verified_human_owner()
            || (matches!(self.kind, ActorKind::Human | ActorKind::Agent) && self.is_lead)
    }

    /// Whether the actor may restore a `Canceled` item back to `Backlog` or `Todo`.
    #[must_use]
    pub const fn can_restore_canceled(&self) -> bool {
        self.can_manual_close()
    }

    /// Whether the actor may trigger a pre-ship revert (`Done -> InReview` when unshipped).
    #[must_use]
    pub const fn can_revert_before_ship(&self) -> bool {
        self.can_manual_close() || matches!(self.kind, ActorKind::Plugin | ActorKind::System)
    }

    /// Maximum evidence trust level this actor may mint directly.
    #[must_use]
    pub const fn max_evidence_trust(&self) -> EvidenceTrustLevel {
        match self.kind {
            ActorKind::Human if self.is_human_owner => EvidenceTrustLevel::VerifiedHuman,
            ActorKind::Plugin => EvidenceTrustLevel::VerifiedExternal,
            ActorKind::System => EvidenceTrustLevel::KernelObserved,
            ActorKind::Human | ActorKind::Agent => EvidenceTrustLevel::UnverifiedClaim,
        }
    }
}

/// Assignment of a human or agent principal to a work item with a role.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct WorkAssignment {
    /// Target work item thread identifier.
    pub thread_id: i64,
    /// Principal kind (`human` or `agent`).
    pub principal_kind: PrincipalKind,
    /// Agent identifier (required when `principal_kind == Agent`, forbidden for `Human`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub agent_id: Option<String>,
    /// Role held on the item.
    pub role: AssignmentRole,
    /// Optional human-readable display name.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub display_name: Option<String>,
}

/// Structured pull-request metadata attached to [`EvidenceKind::Pr`] evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct PrEvidenceInfo {
    /// Repository slug (`owner/repo`).
    pub repo: String,
    /// Pull request number.
    pub number: u64,
    /// Head commit SHA, if observed.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub head_sha: Option<String>,
    /// Merge commit SHA once merged.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub merge_commit_sha: Option<String>,
    /// Current merge lifecycle state.
    pub merge_state: MergeState,
    /// Position in the repository merge queue when known from GraphQL; `None` otherwise.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub merge_queue_position: Option<u32>,
}

/// Aggregated CI check-suite counts attached to [`EvidenceKind::CiSuite`] evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct CiSuiteEvidenceInfo {
    /// Commit SHA evaluated by the CI suite.
    pub head_sha: String,
    /// Number of passed checks.
    pub passed_count: u32,
    /// Number of failed checks.
    pub failed_count: u32,
    /// Number of pending checks.
    pub pending_count: u32,
    /// Total number of checks expected on this commit SHA.
    pub total_count: u32,
}

/// Release build or deployment metadata attached to `InBuild` / `Deployed` evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct BuildEvidenceInfo {
    /// Target platform identifier (for example `"ios"`, `"mac"`, or `"server"`).
    pub platform: String,
    /// Build number string.
    pub build_number: String,
    /// Optional marketing version string.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub version: Option<String>,
    /// Commit SHA built into the artifact.
    pub commit_sha: String,
    /// Optional release tag.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub release_tag: Option<String>,
}

/// Typed detail payload accompanying a [`WorkEvidence`] record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum EvidenceDetail {
    /// No structured detail payload.
    #[default]
    None,
    /// Pull-request metadata.
    Pr(PrEvidenceInfo),
    /// Aggregated CI check-suite counts.
    CiSuite(CiSuiteEvidenceInfo),
    /// Release build or deployment metadata.
    Build(BuildEvidenceInfo),
}

/// Typed proof or provenance record associated with a work item.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct WorkEvidence {
    /// Evidence row identifier.
    pub id: i64,
    /// Owning work item thread identifier.
    pub thread_id: i64,
    /// Evidence kind.
    pub kind: EvidenceKind,
    /// Canonical URI identifying the external or internal proof object.
    pub external_uri: String,
    /// Optional external reference key (for example `"github:owner/repo#42"`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub external_id: Option<String>,
    /// Optional commit SHA linked to the evidence.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub commit_sha: Option<String>,
    /// Observed state of the evidence.
    pub state: EvidenceState,
    /// Trust provenance stamped by the kernel or verified connector.
    pub trust_level: EvidenceTrustLevel,
    /// Source plugin or subsystem identifier.
    pub source_plugin: String,
    /// Observation timestamp in epoch milliseconds.
    pub observed_at_ms: i64,
    /// Optional structured detail payload.
    #[cfg_attr(feature = "serde", serde(default))]
    pub detail: EvidenceDetail,
}

/// Single Definition-of-Done check row evaluated before entering [`WorkStatus::Done`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct WorkCheck {
    /// Check row identifier.
    pub id: i64,
    /// Check kind defining which evidence trust levels satisfy it.
    pub kind: CheckKind,
    /// Short human-readable label.
    pub label: String,
    /// Optional external binding reference (for example `"github:owner/repo#42"`).
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub target_ref: Option<String>,
    /// Whether this check gates completion.
    pub required: bool,
    /// Current evaluation status.
    pub status: CheckStatus,
    /// Evidence identifier that satisfied this check, if any.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub satisfied_by_evidence_id: Option<i64>,
    /// Trust level of the evidence that satisfied this check, if any.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub satisfied_trust_level: Option<EvidenceTrustLevel>,
    /// Actor kind that satisfied or waived this check, if any.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub satisfied_by_actor_kind: Option<ActorKind>,
    /// Mandatory reason recorded when a required check is waived.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub waive_reason: Option<String>,
}

/// Projection of a child work item used by `DoD` evaluation and finish-line ordering.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ChildWorkItem {
    /// Child thread identifier.
    pub thread_id: i64,
    /// Display key (for example `"OS-426"`).
    pub key: String,
    /// Short title.
    pub title: String,
    /// Child lifecycle stage.
    pub stage: WorkStatus,
    /// Whether this child gates its parent's completion.
    pub required: bool,
    /// Sibling thread identifiers this child explicitly depends on.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Vec::is_empty")
    )]
    pub depends_on_child_ids: Vec<i64>,
}

/// Directed edge between two work items used for cycle detection and ordering.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct RelationEdge {
    /// Source thread identifier.
    pub from_thread_id: i64,
    /// Target thread identifier.
    pub to_thread_id: i64,
    /// Relation semantics.
    pub kind: RelationKind,
}

/// Enriched relation reference attached to a work item for deriving flags and status lines.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct RelationTarget {
    /// Relation semantics.
    pub kind: RelationKind,
    /// Edge direction relative to the subject work item.
    pub direction: RelationDirection,
    /// Related thread identifier.
    pub thread_id: i64,
    /// Display key of the related item (for example `"OS-431"`).
    pub key: String,
    /// Lifecycle stage of the related item.
    pub stage: WorkStatus,
    /// Optional handoff or context note.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub note: Option<String>,
    /// Relation creation timestamp in epoch milliseconds.
    pub created_at_ms: i64,
}

/// Typed refusal returned by pure lifecycle, `DoD`, assignment, and relation guards.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum WorkRefusal {
    /// Transition is not present in the canonical lifecycle matrix.
    #[error("illegal transition from {from:?} to {to:?}")]
    InvalidTransition {
        /// Current lifecycle stage.
        from: WorkStatus,
        /// Requested target stage.
        to: WorkStatus,
    },
    /// Required `DoD` checks remain unmet.
    #[error("unmet required checks prevent moving to done")]
    UnmetChecks {
        /// Identifiers of pending, failed, or untrusted required checks.
        check_ids: Vec<i64>,
    },
    /// Every required child was canceled without any completed child or passing parent check.
    #[error("all required children are canceled; lead or owner must decide")]
    AllRequiredChildrenCanceled,
    /// Item has zero required checks and zero required children and was not manually closed by a
    /// lead or human owner.
    #[error("0-check manual close requires lead or human owner")]
    ZeroChecksManualCloseRequired,
    /// Pre-ship revert was requested after build or deployment evidence already shipped the item.
    #[error("cannot revert a done item after it has shipped in a build or deploy")]
    CannotRevertShippedItem,
    /// Action is restricted to the authenticated human owner.
    #[error("only the human owner may satisfy owner_accepted or waive a required check")]
    OwnerRequired,
    /// Evidence trust level is insufficient to satisfy the given check kind.
    #[error("evidence trust level {0:?} cannot satisfy check kind {1:?}")]
    InsufficientEvidenceTrust(EvidenceTrustLevel, CheckKind),
    /// Adding the proposed `blocks` or `depends_on` edge would create a dependency cycle.
    #[error("relation {kind:?} from {from} to {to} would create a cycle")]
    RelationCycle {
        /// Source thread identifier.
        from: i64,
        /// Target thread identifier.
        to: i64,
        /// Proposed relation kind.
        kind: RelationKind,
    },
    /// Waiving a required check requires a non-blank reason.
    #[error("waive reason is required")]
    WaiveReasonRequired,
    /// Required child items are still active.
    #[error("open required children prevent moving to done")]
    OpenRequiredChildren {
        /// Identifiers of active required child threads.
        child_ids: Vec<i64>,
    },
    /// Action requires the item's lead or the human owner.
    #[error("only the lead or human owner may perform this action")]
    LeadOrOwnerRequired,
    /// Agent-initiated 0-check manual close requires a non-blank reason.
    #[error("manual close reason is required for agent lead")]
    ManualCloseReasonRequired,
    /// Relation edge connects a work item to itself.
    #[error("work item {thread_id} cannot relate to itself")]
    SelfRelation {
        /// Self-referential thread identifier.
        thread_id: i64,
    },
    /// Assignment violates principal bijection, single-lead, or uniqueness constraints.
    #[error("invalid assignment: {reason}")]
    InvalidAssignment {
        /// Technical explanation of the constraint violation.
        reason: String,
    },
}

/// Result of evaluating a work item's 4-layer Definition of Done.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum DodOutcome {
    /// All required checks and required children are satisfied via valid proof or waiver.
    SatisfiedVerified,
    /// Zero required checks and zero required children, with an authorized manual close requested.
    ManualCloseAllowed,
    /// Every required child was canceled and no required child or parent check passed.
    AllRequiredChildrenCanceled,
    /// One or more required checks or required children remain unmet.
    Unmet {
        /// Required checks that are pending or lack valid trust/waiver metadata.
        pending_check_ids: Vec<i64>,
        /// Required checks in `Failed` state.
        failed_check_ids: Vec<i64>,
        /// Required children still in an active stage.
        open_child_ids: Vec<i64>,
    },
    /// Zero required checks and zero required children, without authorized manual close.
    ZeroChecksRequiresLeadOrOwner,
}

/// Derived (non-stored) board projection flags computed from canonical state and evidence.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
#[expect(
    clippy::struct_excessive_bools,
    reason = "independent derived board projection flags"
)]
pub struct DerivedFlags {
    /// Whether the item should pin to the owner's attention banner.
    pub needs_you: bool,
    /// Whether the item requires an explicit lead or owner decision.
    pub needs_decision: bool,
    /// Machine-readable reason for `needs_decision`, if any.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub needs_decision_reason: Option<String>,
    /// Whether the item is blocked by a dependency, failing check, plan step, or outage.
    pub blocked: bool,
    /// Human-readable primary blocker description, if blocked.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub blocked_reason: Option<String>,
    /// Timestamp in epoch milliseconds when the primary blocker started, if known.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub blocked_since_ms: Option<i64>,
    /// Whether verified `InBuild` or `Deployed` evidence exists for this item.
    pub is_shipped: bool,
    /// Build chip text gated on `build_tracking_enabled`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub build_label: Option<String>,
    /// Post-done shipped news label derived from verified build/deploy evidence.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub shipped_label: Option<String>,
    /// Whether one or more `regression_of` items point to this item.
    pub regression_found: bool,
}

/// Compact proof rollup counts for a work item's board card.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct ProofSummary {
    /// Total number of required checks.
    pub required_total: u32,
    /// Number of required checks validly passed by trusted evidence.
    pub required_passed: u32,
    /// Number of required checks currently failed.
    pub required_failed: u32,
    /// Number of required checks validly waived by the human owner.
    pub required_waived: u32,
    /// Total number of required child items.
    pub children_required_total: u32,
    /// Number of required child items in `Done`.
    pub children_done: u32,
    /// Number of required child items in `Canceled`.
    pub children_canceled: u32,
    /// Deterministic short description of the next missing proof, if any.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub next_missing_proof: Option<String>,
}
