//! Zero-I/O Zanzibar-style relationship-based access control (`ReBAC`) for OpenSecond spaces,
//! rooms, and tasks bridged onto [`opensecond_rebac`] and [`opensecond_capability`].
//!
//! This module preserves OpenSecond's pure domain-core boundary (zero filesystem/network I/O, no
//! ambient wall clock, no global state) while providing:
//! - Declarative [`SchemaRegistry`] modeling `org` -> `space` -> `room` -> `task` role inheritance
//!   (`owner`, `admin`, `member`, `viewer`, `approver`), nested `team#member` usersets, and
//!   downward-inheriting `banned` exclusions via `TupleToUserset`, `ComputedUserset`, and
//!   `Exclusion` (`opensecond_schema`).
//! - Monotonic `Zookie` causality snapshots preventing `New-Enemy` stale reads across async or
//!   lagging [`SnapshotView`] replicas.
//! - Attenuated, time-bounded, use-limited, revocable share links ([`ShareLedger`], [`ShareGrant`])
//!   with constant-time SHA-256 token verification and tracked tuple cleanup on revocation.
//! - A fail-closed `can_approve` bridge ([`SpaceAccess::resolve_approver_authority`],
//!   [`SpaceAccess::can_approve_action`], [`SpaceAccess::grant_elevation`]) connecting `opensecond-rebac`
//!   membership + witness proofs with [`opensecond_capability`] authority tiers, [`fixed_core`] content
//!   raising, and [`ElevationLifecycle`] single-use grant minting.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use opensecond_capability::{
    Authority, CapabilityGrant, ElevationError, ElevationLifecycle, GrantId, PrincipalId,
};
pub use opensecond_rebac::{
    CheckError, CheckOutcome, ContentDigest, DEFAULT_MAX_DEPTH, DEFAULT_MAX_NODES, EvalConfig,
    Evaluator, IdError, NamespaceSchema, ObjectId, ObjectRef, ProofWitness, RebacError,
    RelationName, RewriteExpr, SchemaError, SchemaRegistry, ShareError, ShareGrant, ShareGrantSpec,
    ShareLedger, ShareRedemption, ShareTokenId, SnapshotView, SubjectRef, TupleKey, TupleStore,
    TypeName, UsersetBranch, UsersetNode, UsersetTree, Zookie, hash_share_token, redeem_share,
    revoke_object_shares, revoke_share,
};

use crate::agents::AgentId;
use crate::approvals::fixed_core::{self, Policy, PolicyError};
use crate::approvals::{ActionKind, Approver, ApproverId};
use crate::compute::PrincipalKind;
use crate::ids::{RoomId, SpaceId};
use crate::task::{ProjectId, TaskId};

/// Namespace type name for human user principals (`user:<id>`).
pub const TYPE_USER: &str = "user";

/// Namespace type name for agent principals (`agent:<slug>`).
pub const TYPE_AGENT: &str = "agent";

/// Namespace type name for reusable team groups (`team:<id>#member`).
pub const TYPE_TEAM: &str = "team";

/// Namespace type name for top-level organizations (`org:<id>`).
pub const TYPE_ORG: &str = "org";

/// Namespace type name for collaborative spaces and projects (`space:<id>`).
pub const TYPE_SPACE: &str = "space";

/// Namespace type name for rooms and threads (`room:<id>`).
pub const TYPE_ROOM: &str = "room";

/// Namespace type name for tasks and subtasks (`task:<id>`).
pub const TYPE_TASK: &str = "task";

/// Relation name linking a child resource to its parent (`space -> org`, `room -> space`,
/// `task -> room`, or nested `room`/`task`/`space` parents).
pub const REL_PARENT: &str = "parent";

/// Relation name for direct or inherited resource owners.
pub const REL_OWNER: &str = "owner";

/// Relation name for administrators (includes `owner`).
pub const REL_ADMIN: &str = "admin";

/// Relation name for workspace/room members (includes `admin` and `owner`).
pub const REL_MEMBER: &str = "member";

/// Relation name for read-only viewers (includes `member`, `admin`, and `owner`).
pub const REL_VIEWER: &str = "viewer";

/// Relation name for designated approvers (includes `owner`).
pub const REL_APPROVER: &str = "approver";

/// Relation name for explicit exclusions/bans overriding inherited permissions.
pub const REL_BANNED: &str = "banned";

/// Relation name binding an agent (`agent:<id>`) to its single owning Space (`space:<id>`).
pub const REL_HOME_SPACE: &str = "home_space";

/// Relation name marking an external-principal agent (`agent:<id>#external_principal@space:<id>`).
pub const REL_EXTERNAL_PRINCIPAL: &str = "external_principal";

/// Computed relation selecting internal-specialist agents in a Space (`home_space - external_principal`).
pub const REL_INTERNAL_SPECIALIST: &str = "internal_specialist";

/// Computed permission requiring `owner - banned`.
pub const REL_EFFECTIVE_OWNER: &str = "effective_owner";

/// Computed permission requiring `viewer - banned`.
pub const REL_CAN_VIEW: &str = "can_view";

/// Computed permission requiring `member - banned`.
pub const REL_CAN_EDIT: &str = "can_edit";

/// Computed permission requiring `admin - banned`.
pub const REL_CAN_MANAGE: &str = "can_manage";

/// Computed permission requiring `(member & approver) - banned`.
pub const REL_CAN_APPROVE: &str = "can_approve";

/// Prefix used inside `space:project-<id>` object identifiers.
const PROJECT_SPACE_PREFIX: &str = "project-";

/// Assignable base roles on OpenSecond `org`, `space`, `room`, and `task` objects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Role {
    /// Read-only access.
    Viewer,
    /// Contributor/editor access.
    Member,
    /// Administrative management access (does not automatically grant `approver`).
    Admin,
    /// Full ownership (implies `admin`, `member`, `viewer`, and `approver`).
    Owner,
    /// Designated approver role; requires `member` as well to hold [`Permission::CanApprove`].
    Approver,
}

impl Role {
    /// Every assignable [`Role`] variant.
    pub const ALL: [Self; 5] = [
        Self::Viewer,
        Self::Member,
        Self::Admin,
        Self::Owner,
        Self::Approver,
    ];

    /// Canonical relation name string for this role.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => REL_VIEWER,
            Self::Member => REL_MEMBER,
            Self::Admin => REL_ADMIN,
            Self::Owner => REL_OWNER,
            Self::Approver => REL_APPROVER,
        }
    }

    /// Parses this role into a validated [`RelationName`].
    ///
    /// # Errors
    ///
    /// Returns [`IdError`] if the underlying constant violates identifier rules.
    pub fn relation_name(self) -> Result<RelationName, IdError> {
        RelationName::new(self.as_str())
    }
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Computed effective permissions evaluated with exclusion (`banned`) dominance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    /// Read access (`viewer - banned`).
    CanView,
    /// Write/edit access (`member - banned`).
    CanEdit,
    /// Administrative management access (`admin - banned`).
    CanManage,
    /// Approval capability (`(member & approver) - banned`).
    CanApprove,
    /// Effective non-banned ownership (`owner - banned`).
    EffectiveOwner,
}

impl Permission {
    /// Every computed [`Permission`] variant.
    pub const ALL: [Self; 5] = [
        Self::CanView,
        Self::CanEdit,
        Self::CanManage,
        Self::CanApprove,
        Self::EffectiveOwner,
    ];

    /// Canonical computed relation name string for this permission.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CanView => REL_CAN_VIEW,
            Self::CanEdit => REL_CAN_EDIT,
            Self::CanManage => REL_CAN_MANAGE,
            Self::CanApprove => REL_CAN_APPROVE,
            Self::EffectiveOwner => REL_EFFECTIVE_OWNER,
        }
    }

    /// Parses this permission into a validated [`RelationName`].
    ///
    /// # Errors
    ///
    /// Returns [`IdError`] if the underlying constant violates identifier rules.
    pub fn relation_name(self) -> Result<RelationName, IdError> {
        RelationName::new(self.as_str())
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Attenuated relations eligible for grant through an external [`ShareGrant`].
///
/// Share links are capped at [`ShareRole::Member`] and never confer `admin`, `owner`, or
/// `approver`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShareRole {
    /// Grants direct `viewer` access on the target object when redeemed.
    Viewer,
    /// Grants direct `member` access on the target object when redeemed.
    Member,
}

impl ShareRole {
    /// Canonical relation name string granted upon share redemption.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Viewer => REL_VIEWER,
            Self::Member => REL_MEMBER,
        }
    }

    /// Parses this share role into a validated [`RelationName`].
    ///
    /// # Errors
    ///
    /// Returns [`IdError`] if the underlying constant violates identifier rules.
    pub fn relation_name(self) -> Result<RelationName, IdError> {
        RelationName::new(self.as_str())
    }
}

impl From<ShareRole> for Role {
    fn from(role: ShareRole) -> Self {
        match role {
            ShareRole::Viewer => Self::Viewer,
            ShareRole::Member => Self::Member,
        }
    }
}

impl fmt::Display for ShareRole {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Errors produced by [`SpaceAccess`] mutations, queries, share links, and authority bridging.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum AccessError {
    /// Underlying `opensecond-rebac` identifier, schema, check, or share error.
    #[error(transparent)]
    Rebac(#[from] RebacError),
    /// Approval policy failed OpenSecond fixed-core validation.
    #[error(transparent)]
    Policy(#[from] PolicyError),
    /// `opensecond-capability` elevation state-machine failure.
    #[error(transparent)]
    Elevation(#[from] ElevationError),
    /// A `user:<id>` object identifier could not be converted into a canonical `opensecond-capability`
    /// [`PrincipalId`].
    #[error("user identifier {user_id:?} is not a valid capability principal: {reason}")]
    InvalidCapabilityPrincipal {
        /// Original user object identifier.
        user_id: String,
        /// Validation reason reported by `opensecond-capability`.
        reason: String,
    },
    /// An OpenSecond [`AgentId`] or [`ApproverId`] could not be parsed as a [`PrincipalId`].
    #[error("policy identifier {id:?} is not a valid capability principal: {reason}")]
    InvalidPolicyPrincipal {
        /// Original identifier string.
        id: String,
        /// Validation reason reported by `opensecond-capability`.
        reason: String,
    },
    /// Share issuer does not hold [`Permission::CanManage`] on the target object.
    #[error("issuer `{issuer}` is not authorized to share `{object}`")]
    ShareIssuerUnauthorized {
        /// Issuer attempting to mint the share link.
        issuer: ObjectRef,
        /// Target object being shared.
        object: ObjectRef,
    },
    /// Target object namespace does not declare the requested relation.
    #[error("object `{object}` (namespace `{ty}`) does not define relation `{relation}`")]
    UnsupportedRelation {
        /// Target object reference.
        object: ObjectRef,
        /// Namespace type of `object`.
        ty: TypeName,
        /// Undeclared relation name.
        relation: String,
    },
    /// Decider lacked the `ReBAC` membership or capability authority needed to decide an elevation.
    #[error("approval denied at Zookie {evaluated_at}: {reason}")]
    ApprovalDenied {
        /// Structured reason why approval was denied.
        reason: ApprovalDenyReason,
        /// Causal `Zookie` revision of the evaluated snapshot.
        evaluated_at: Zookie,
    },
    /// An external-principal agent cannot be bound to the Personal Space.
    #[error("external_principal agents cannot be bound to the Personal Space")]
    ExternalPrincipalInPersonalSpace,
}

impl From<IdError> for AccessError {
    fn from(err: IdError) -> Self {
        Self::Rebac(RebacError::from(err))
    }
}

impl From<SchemaError> for AccessError {
    fn from(err: SchemaError) -> Self {
        Self::Rebac(RebacError::from(err))
    }
}

impl From<CheckError> for AccessError {
    fn from(err: CheckError) -> Self {
        Self::Rebac(RebacError::from(err))
    }
}

impl From<ShareError> for AccessError {
    fn from(err: ShareError) -> Self {
        Self::Rebac(RebacError::from(err))
    }
}

/// Structured explanation for why a candidate approver was denied by the authority bridge.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum ApprovalDenyReason {
    /// Subject does not satisfy [`Permission::CanApprove`] on the resource (missing membership,
    /// missing approver grant, or explicitly banned).
    NotRebacApprover,
    /// Subject is not a direct human `user:<id>` principal (for example, an `agent:` or wildcard).
    NonHumanPrincipal,
    /// Subject holds [`Permission::CanApprove`] in the graph, but lacks the required
    /// [`opensecond_capability::Authority`] tier (for example, `Issuer` cannot approve a fixed-core
    /// `Owner` action).
    InsufficientAuthority {
        /// Minimum authority required by the capability policy.
        required: Authority,
        /// Authority derived from the decider's `ReBAC` standing.
        actual: Authority,
    },
}

impl fmt::Display for ApprovalDenyReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRebacApprover => {
                f.write_str("subject does not hold `can_approve` on target resource")
            }
            Self::NonHumanPrincipal => {
                f.write_str("only direct `user:<id>` principals can authorize approvals")
            }
            Self::InsufficientAuthority { required, actual } => {
                write!(
                    f,
                    "derived authority `{actual}` does not satisfy required `{required}`"
                )
            }
        }
    }
}

/// Cryptographically inspectable witness proving a decider holds both `ReBAC` approval rights and
/// sufficient [`opensecond_capability::Authority`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalProof {
    /// Authority tier conferred onto the decider by the `ReBAC` graph.
    pub authority: Authority,
    /// Proof tree witnessing [`Permission::CanApprove`] on the resource.
    pub can_approve_witness: ProofWitness,
    /// Proof tree witnessing [`Permission::EffectiveOwner`] when `authority == Authority::Owner`.
    pub owner_witness: Option<ProofWitness>,
    /// Snapshot causal `Zookie` revision at which the proof was evaluated.
    pub evaluated_at: Zookie,
}

/// Algebraic decision returned by `can_approve` authority-bridge evaluations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApprovalDecision {
    /// Decider is authorized with an inspectable [`ApprovalProof`].
    Allowed(Box<ApprovalProof>),
    /// Decider is denied with a structured [`ApprovalDenyReason`].
    Denied {
        /// Why approval was denied.
        reason: ApprovalDenyReason,
        /// Snapshot causal `Zookie` revision at which denial was evaluated.
        evaluated_at: Zookie,
    },
}

impl ApprovalDecision {
    /// Returns `true` when the decision is [`ApprovalDecision::Allowed`].
    #[must_use]
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed(_))
    }

    /// Returns the attached [`ApprovalProof`] when allowed.
    #[must_use]
    pub const fn proof(&self) -> Option<&ApprovalProof> {
        match self {
            Self::Allowed(proof) => Some(proof),
            Self::Denied { .. } => None,
        }
    }
}

/// Input parameters for evaluating whether a decider can approve an OpenSecond agent action.
#[derive(Clone, Debug)]
pub struct ActionApprovalQuery<'a> {
    /// Subject attempting to approve the action (must be `user:<id>` to succeed).
    pub decider: &'a SubjectRef,
    /// Target `ReBAC` resource (`org`, `space`, `room`, or `task`) scoping the action.
    pub resource: &'a ObjectRef,
    /// Acting OpenSecond agent requesting the outward effect.
    pub agent: &'a AgentId,
    /// Action kind declared by the agent before fixed-core content raising.
    pub declared_kind: ActionKind,
    /// Optional outward payload text checked by [`fixed_core::raise`] (for zero-width smuggling
    /// and payment/credential/secret keywords).
    pub text: Option<&'a str>,
    /// Short summary checked by [`fixed_core::raise`].
    pub summary: &'a str,
    /// Configured per-agent approval policies validated against [`fixed_core::policy_table`].
    pub policies: &'a [Policy],
    /// Optional minimum causal `Zookie` required on the snapshot (`New-Enemy` protection).
    pub min_zookie: Option<Zookie>,
}

/// Result of [`SpaceAccess::can_approve_action`], combining OpenSecond's raised kind and effective
/// approver with the `ReBAC` + `opensecond-capability` [`ApprovalDecision`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActionApprovalOutcome {
    /// Effective [`ActionKind`] after [`fixed_core::raise`].
    pub raised_kind: ActionKind,
    /// Effective [`Approver`] resolved by OpenSecond's fixed-core policy rules.
    pub effective_approver: Approver,
    /// Final `ReBAC` + capability authorization decision.
    pub decision: ApprovalDecision,
}

/// Result of successfully authorizing and minting a [`CapabilityGrant`] through
/// [`SpaceAccess::grant_elevation`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElevationGrant {
    /// Single-use, exact-payload [`CapabilityGrant`] minted by [`ElevationLifecycle::grant`].
    pub grant: CapabilityGrant,
    /// `ReBAC` + capability proof authorizing the decider who minted `grant`.
    pub proof: ApprovalProof,
}

/// Parameters required to issue an attenuated, expiring share link through
/// [`SpaceAccess::issue_share_link`].
#[derive(Clone, Debug)]
pub struct ShareLinkSpec<'a> {
    /// Unique identifier for the share grant record.
    pub id: ShareTokenId,
    /// High-entropy raw bearer token bytes (hashed immediately with domain-tagged SHA-256).
    pub raw_token: &'a [u8],
    /// Target resource object granted upon redemption.
    pub object: ObjectRef,
    /// Attenuated role (`viewer` or `member`) granted on `object`.
    pub role: ShareRole,
    /// Issuer principal (must hold [`Permission::CanManage`] on `object`).
    pub issuer: ObjectRef,
    /// Issuance Unix timestamp (seconds).
    pub issued_at: u64,
    /// Expiration Unix timestamp (seconds, strictly greater than `issued_at`).
    pub expires_at: u64,
    /// Maximum redemptions permitted (`>= 1`).
    pub max_uses: u32,
    /// Optional minimum causal `Zookie` required when verifying issuer management rights.
    pub min_zookie: Option<Zookie>,
}

/// Summary returned after revoking one or all share links on an object.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShareRevocationReport {
    /// Number of [`ShareGrant`] records transitioned from active to revoked.
    pub newly_revoked_grants: usize,
    /// Number of redeemed tuples deleted from the tuple store.
    pub revoked_tuples: usize,
    /// Store causal `Zookie` revision after revocation and optional tuple removal.
    pub zookie: Zookie,
}

/// Builds a validated [`ObjectRef`] for a human user (`user:<user_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if `user_id` violates [`ObjectId`] validation rules.
pub fn user_object(user_id: &str) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_USER, user_id)
}

/// Builds a validated [`SubjectRef::Direct`] for a human user (`user:<user_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if `user_id` violates [`ObjectId`] validation rules.
pub fn user_subject(user_id: &str) -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_USER, user_id)
}

/// Builds a validated [`ObjectRef`] for an OpenSecond agent (`agent:<agent_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the agent slug violates [`ObjectId`] rules.
pub fn agent_object(agent: &AgentId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_AGENT, agent.as_str())
}

/// Extracts an [`AgentId`] from an `agent:<id>` [`ObjectRef`], if valid.
#[must_use]
pub fn parse_agent_ref(object: &ObjectRef) -> Option<AgentId> {
    if object.ty.as_str() != TYPE_AGENT {
        return None;
    }
    AgentId::parse(object.id.as_str()).ok()
}

/// Builds a validated [`SubjectRef::Direct`] for an OpenSecond agent (`agent:<agent_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the agent slug violates [`ObjectId`] rules.
pub fn agent_subject(agent: &AgentId) -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_AGENT, agent.as_str())
}

/// Builds a validated [`ObjectRef`] for a numeric [`SpaceId`] (`space:<id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the formatted identifier violates [`ObjectId`] rules.
pub fn numeric_space_ref(space: SpaceId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_SPACE, space.get().to_string())
}

/// Builds a validated [`SubjectRef::Direct`] for a numeric [`SpaceId`] (`space:<id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the formatted identifier violates [`ObjectId`] rules.
pub fn space_subject(space: SpaceId) -> Result<SubjectRef, IdError> {
    SubjectRef::direct(TYPE_SPACE, space.get().to_string())
}

/// Builds a validated [`SubjectRef::Direct`] for an OpenSecond external [`ApproverId`]
/// (`user:<approver>`).
///
/// # Errors
///
/// Returns [`IdError`] if the approver id violates [`ObjectId`] rules.
pub fn approver_subject(approver: &ApproverId) -> Result<SubjectRef, IdError> {
    user_subject(approver.as_str())
}

/// Builds a validated [`ObjectRef`] for a team (`team:<team_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if `team_id` violates [`ObjectId`] rules.
pub fn team_object(team_id: &str) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_TEAM, team_id)
}

/// Builds a validated [`SubjectRef::Userset`] referencing all members of a team
/// (`team:<team_id>#member`).
///
/// # Errors
///
/// Returns [`IdError`] if `team_id` violates [`ObjectId`] rules.
pub fn team_members(team_id: &str) -> Result<SubjectRef, IdError> {
    SubjectRef::userset(TYPE_TEAM, team_id, REL_MEMBER)
}

/// Builds a validated [`ObjectRef`] for an organization (`org:<org_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if `org_id` violates [`ObjectId`] rules.
pub fn org_ref(org_id: &str) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_ORG, org_id)
}

/// Builds a validated [`ObjectRef`] for a collaborative space (`space:<space_id>`).
///
/// # Errors
///
/// Returns [`IdError`] if `space_id` violates [`ObjectId`] rules.
pub fn space_ref(space_id: &str) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_SPACE, space_id)
}

/// Builds a validated [`ObjectRef`] mapping an OpenSecond [`ProjectId`] onto a space
/// (`space:project-<id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the formatted identifier violates [`ObjectId`] rules.
pub fn project_space_ref(project: ProjectId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(
        TYPE_SPACE,
        format!("{PROJECT_SPACE_PREFIX}{}", project.get()),
    )
}

/// Extracts an OpenSecond [`ProjectId`] from a `space:project-<id>` [`ObjectRef`], if present.
#[must_use]
pub fn parse_project_space_ref(object: &ObjectRef) -> Option<ProjectId> {
    if object.ty.as_str() != TYPE_SPACE {
        return None;
    }
    let raw = object.id.as_str().strip_prefix(PROJECT_SPACE_PREFIX)?;
    raw.parse::<i64>().ok().map(ProjectId::new)
}

/// Builds a validated [`ObjectRef`] for an OpenSecond [`RoomId`] (`room:<id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the numeric id is negative or fails [`ObjectId`] validation.
pub fn room_ref(room: RoomId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_ROOM, room.get().to_string())
}

/// Extracts an OpenSecond [`RoomId`] from a `room:<id>` [`ObjectRef`], if numeric.
#[must_use]
pub fn parse_room_ref(object: &ObjectRef) -> Option<RoomId> {
    if object.ty.as_str() != TYPE_ROOM {
        return None;
    }
    object.id.as_str().parse::<i64>().ok().map(RoomId::new)
}

/// Builds a validated [`ObjectRef`] for an OpenSecond [`TaskId`] (`task:<id>`).
///
/// # Errors
///
/// Returns [`IdError`] if the numeric id is negative or fails [`ObjectId`] validation.
pub fn task_ref(task: TaskId) -> Result<ObjectRef, IdError> {
    ObjectRef::from_parts(TYPE_TASK, task.get().to_string())
}

/// Extracts an OpenSecond [`TaskId`] from a `task:<id>` [`ObjectRef`], if numeric.
#[must_use]
pub fn parse_task_ref(object: &ObjectRef) -> Option<TaskId> {
    if object.ty.as_str() != TYPE_TASK {
        return None;
    }
    object.id.as_str().parse::<i64>().ok().map(TaskId::new)
}

fn hierarchical_namespace(ty: TypeName) -> Result<NamespaceSchema, RebacError> {
    let r_parent = RelationName::new(REL_PARENT)?;
    let r_owner = RelationName::new(REL_OWNER)?;
    let r_admin = RelationName::new(REL_ADMIN)?;
    let r_member = RelationName::new(REL_MEMBER)?;
    let r_viewer = RelationName::new(REL_VIEWER)?;
    let r_approver = RelationName::new(REL_APPROVER)?;
    let r_banned = RelationName::new(REL_BANNED)?;

    let ns = NamespaceSchema::new(ty)
        .with_relation(r_parent.clone(), RewriteExpr::this())?
        .with_relation(
            r_owner.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::tuple_to_userset(r_parent.clone(), r_owner.clone()),
            ]),
        )?
        .with_relation(
            r_admin.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(r_owner.clone()),
                RewriteExpr::tuple_to_userset(r_parent.clone(), r_admin.clone()),
            ]),
        )?
        .with_relation(
            r_member.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(r_admin.clone()),
                RewriteExpr::tuple_to_userset(r_parent.clone(), r_member.clone()),
            ]),
        )?
        .with_relation(
            r_viewer.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(r_member.clone()),
                RewriteExpr::tuple_to_userset(r_parent.clone(), r_viewer),
            ]),
        )?
        .with_relation(
            r_approver.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::computed(r_owner.clone()),
                RewriteExpr::tuple_to_userset(r_parent.clone(), r_approver.clone()),
            ]),
        )?
        .with_relation(
            r_banned.clone(),
            RewriteExpr::union([
                RewriteExpr::this(),
                RewriteExpr::tuple_to_userset(r_parent, r_banned.clone()),
            ]),
        )?;

    add_permission_rewrites(ns, r_owner, r_admin, r_member, r_approver, &r_banned)
}

fn add_permission_rewrites(
    ns: NamespaceSchema,
    r_owner: RelationName,
    r_admin: RelationName,
    r_member: RelationName,
    r_approver: RelationName,
    r_banned: &RelationName,
) -> Result<NamespaceSchema, RebacError> {
    let r_viewer = RelationName::new(REL_VIEWER)?;
    let r_effective_owner = RelationName::new(REL_EFFECTIVE_OWNER)?;
    let r_can_view = RelationName::new(REL_CAN_VIEW)?;
    let r_can_edit = RelationName::new(REL_CAN_EDIT)?;
    let r_can_manage = RelationName::new(REL_CAN_MANAGE)?;
    let r_can_approve = RelationName::new(REL_CAN_APPROVE)?;

    let not_banned = |base: RewriteExpr| -> RewriteExpr {
        RewriteExpr::exclusion(base, RewriteExpr::computed(r_banned.clone()))
    };

    Ok(ns
        .with_relation(
            r_effective_owner,
            not_banned(RewriteExpr::computed(r_owner)),
        )?
        .with_relation(r_can_view, not_banned(RewriteExpr::computed(r_viewer)))?
        .with_relation(
            r_can_edit,
            not_banned(RewriteExpr::computed(r_member.clone())),
        )?
        .with_relation(r_can_manage, not_banned(RewriteExpr::computed(r_admin)))?
        .with_relation(
            r_can_approve,
            not_banned(RewriteExpr::intersection([
                RewriteExpr::computed(r_member),
                RewriteExpr::computed(r_approver),
            ])),
        )?)
}

/// Builds and validates the canonical OpenSecond workspace [`SchemaRegistry`].
///
/// Namespaces modeled:
/// - `user`, `agent`: leaf principals
/// - `team`: `member` usersets
/// - `org`: root `owner > admin > member > viewer`, `approver` (includes `owner`), `banned`
///   exclusion, and computed permissions (`effective_owner`, `can_view`, `can_edit`, `can_manage`,
///   `can_approve`)
/// - `space`, `room`, `task`: hierarchical resources inheriting roles and `banned` downward across
///   `parent` edges (`org -> space -> room -> task` as well as nested sub-rooms and subtasks)
/// - `scope`: a Channel, Thread or Task (ADR 0045 Section 3): `#` Channels are open to their
///   Space's members through `public_in`, `🔒` ones only to their own members, bounded Scopes
///   inherit their parent's members through `bounded_in`, and a `thread_guest` sees its one
///   bounded Scope and nothing above it ([`crate::scope`])
///
/// # Errors
///
/// Returns [`RebacError`] if schema construction or validation fails.
pub fn opensecond_schema() -> Result<SchemaRegistry, RebacError> {
    let ty_user = TypeName::new(TYPE_USER)?;
    let ty_agent = TypeName::new(TYPE_AGENT)?;
    let ty_team = TypeName::new(TYPE_TEAM)?;
    let ty_org = TypeName::new(TYPE_ORG)?;
    let ty_space = TypeName::new(TYPE_SPACE)?;
    let ty_room = TypeName::new(TYPE_ROOM)?;
    let ty_task = TypeName::new(TYPE_TASK)?;

    let r_owner = RelationName::new(REL_OWNER)?;
    let r_admin = RelationName::new(REL_ADMIN)?;
    let r_member = RelationName::new(REL_MEMBER)?;
    let r_viewer = RelationName::new(REL_VIEWER)?;
    let r_approver = RelationName::new(REL_APPROVER)?;
    let r_banned = RelationName::new(REL_BANNED)?;

    let org_ns = NamespaceSchema::new(ty_org)
        .with_relation(r_owner.clone(), RewriteExpr::this())?
        .with_relation(
            r_admin.clone(),
            RewriteExpr::union([RewriteExpr::this(), RewriteExpr::computed(r_owner.clone())]),
        )?
        .with_relation(
            r_member.clone(),
            RewriteExpr::union([RewriteExpr::this(), RewriteExpr::computed(r_admin.clone())]),
        )?
        .with_relation(
            r_viewer,
            RewriteExpr::union([RewriteExpr::this(), RewriteExpr::computed(r_member.clone())]),
        )?
        .with_relation(
            r_approver.clone(),
            RewriteExpr::union([RewriteExpr::this(), RewriteExpr::computed(r_owner.clone())]),
        )?
        .with_relation(r_banned.clone(), RewriteExpr::this())?;
    let org_ns =
        add_permission_rewrites(org_ns, r_owner, r_admin, r_member, r_approver, &r_banned)?;

    let team_ns = NamespaceSchema::new(ty_team)
        .with_relation(RelationName::new(REL_MEMBER)?, RewriteExpr::this())?;

    let r_home_space = RelationName::new(REL_HOME_SPACE)?;
    let r_external_principal = RelationName::new(REL_EXTERNAL_PRINCIPAL)?;
    let r_internal_specialist = RelationName::new(REL_INTERNAL_SPECIALIST)?;
    let agent_ns = NamespaceSchema::new(ty_agent)
        .with_relation(r_home_space.clone(), RewriteExpr::this())?
        .with_relation(r_external_principal.clone(), RewriteExpr::this())?
        .with_relation(
            r_internal_specialist,
            RewriteExpr::exclusion(
                RewriteExpr::computed(r_home_space),
                RewriteExpr::computed(r_external_principal),
            ),
        )?;

    let registry = SchemaRegistry::new()
        .with_namespace(NamespaceSchema::new(ty_user))?
        .with_namespace(agent_ns)?
        .with_namespace(team_ns)?
        .with_namespace(org_ns)?
        .with_namespace(hierarchical_namespace(ty_space)?)?
        .with_namespace(hierarchical_namespace(ty_room)?)?
        .with_namespace(hierarchical_namespace(ty_task)?)?
        .with_namespace(crate::scope::scope_namespace()?)?;
    registry.validate()?;
    Ok(registry)
}

/// Zero-I/O OpenSecond `ReBAC` engine managing relationship tuples, monotonic `Zookie` snapshots,
/// attenuated share links, and the `can_approve` <-> `opensecond-capability` authority bridge.
#[derive(Clone, Debug)]
pub struct SpaceAccess {
    schema: SchemaRegistry,
    config: EvalConfig,
    store: TupleStore,
    shares: ShareLedger,
    redeemed_share_tuples: BTreeMap<ShareTokenId, BTreeSet<TupleKey>>,
}

impl SpaceAccess {
    /// Creates an empty [`SpaceAccess`] engine initialized with [`opensecond_schema`] and
    /// [`EvalConfig::default`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if schema initialization or validation fails.
    pub fn new() -> Result<Self, AccessError> {
        Self::with_config(EvalConfig::default())
    }

    /// Creates an empty [`SpaceAccess`] engine with explicit evaluation recursion/node bounds.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `config` has zero bounds or schema validation fails.
    pub fn with_config(config: EvalConfig) -> Result<Self, AccessError> {
        let config = EvalConfig::new(config.max_depth, config.max_nodes)?;
        let schema = opensecond_schema()?;
        Ok(Self {
            schema,
            config,
            store: TupleStore::new(),
            shares: ShareLedger::new(),
            redeemed_share_tuples: BTreeMap::new(),
        })
    }

    /// Returns the store-wide causal `Zookie` revision of this engine.
    #[must_use]
    pub fn revision(&self) -> Zookie {
        self.store.revision()
    }

    /// Returns the latest causal `Zookie` recorded for `object`, if any mutation touched it.
    #[must_use]
    pub fn object_zookie(&self, object: &ObjectRef) -> Option<Zookie> {
        self.store.object_zookie(object)
    }

    /// Returns a read-only reference to the underlying [`TupleStore`].
    #[must_use]
    pub const fn store(&self) -> &TupleStore {
        &self.store
    }

    /// Clones the current [`TupleStore`] as an independent point-in-time snapshot (useful for
    /// modeling lagging read replicas in `New-Enemy` tests and callers).
    #[must_use]
    pub fn snapshot_clone(&self) -> TupleStore {
        self.store.clone()
    }

    /// Returns a read-only reference to the attenuated [`ShareLedger`].
    #[must_use]
    pub const fn shares(&self) -> &ShareLedger {
        &self.shares
    }

    /// Returns a read-only reference to the validated [`SchemaRegistry`].
    #[must_use]
    pub const fn schema(&self) -> &SchemaRegistry {
        &self.schema
    }

    /// Constructs a bounded [`Evaluator`] over the internal schema and config.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if evaluator construction fails validation.
    pub fn evaluator(&self) -> Result<Evaluator<'_>, AccessError> {
        Ok(Evaluator::new(&self.schema, self.config)?)
    }

    fn ensure_relation_declared(
        &self,
        object: &ObjectRef,
        relation: &RelationName,
    ) -> Result<(), AccessError> {
        if self.schema.relation(&object.ty, relation).is_none() {
            return Err(AccessError::UnsupportedRelation {
                object: object.clone(),
                ty: object.ty.clone(),
                relation: relation.to_string(),
            });
        }
        Ok(())
    }

    /// Links `child` to `parent` (`child#parent@parent`), returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `child` does not declare `parent` or `Zookie` overflows.
    pub fn set_parent(
        &mut self,
        child: &ObjectRef,
        parent: &ObjectRef,
    ) -> Result<Zookie, AccessError> {
        let r_parent = RelationName::new(REL_PARENT)?;
        self.ensure_relation_declared(child, &r_parent)?;
        let tuple = TupleKey::new(child.clone(), r_parent, SubjectRef::Direct(parent.clone()));
        Ok(self.store.add(tuple)?)
    }

    /// Removes the parent edge `child#parent@parent`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `child` does not declare `parent` or `Zookie` overflows.
    pub fn remove_parent(
        &mut self,
        child: &ObjectRef,
        parent: &ObjectRef,
    ) -> Result<Zookie, AccessError> {
        let r_parent = RelationName::new(REL_PARENT)?;
        self.ensure_relation_declared(child, &r_parent)?;
        let tuple = TupleKey::new(child.clone(), r_parent, SubjectRef::Direct(parent.clone()));
        Ok(self.store.delete(&tuple)?)
    }

    /// Grants `role` to `subject` on `object`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `object` does not declare `role` or `Zookie` overflows.
    pub fn grant_role(
        &mut self,
        object: &ObjectRef,
        role: Role,
        subject: SubjectRef,
    ) -> Result<Zookie, AccessError> {
        let rel = role.relation_name()?;
        self.ensure_relation_declared(object, &rel)?;
        let tuple = TupleKey::new(object.clone(), rel, subject);
        Ok(self.store.add(tuple)?)
    }

    /// Revokes direct `role` for `subject` on `object`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `object` does not declare `role` or `Zookie` overflows.
    pub fn revoke_role(
        &mut self,
        object: &ObjectRef,
        role: Role,
        subject: SubjectRef,
    ) -> Result<Zookie, AccessError> {
        let rel = role.relation_name()?;
        self.ensure_relation_declared(object, &rel)?;
        let tuple = TupleKey::new(object.clone(), rel, subject);
        Ok(self.store.delete(&tuple)?)
    }

    /// Adds `subject` to `team:<team_id>#member`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `team_id` is invalid or `Zookie` overflows.
    pub fn add_team_member(
        &mut self,
        team_id: &str,
        subject: SubjectRef,
    ) -> Result<Zookie, AccessError> {
        let team = team_object(team_id)?;
        let rel = RelationName::new(REL_MEMBER)?;
        self.ensure_relation_declared(&team, &rel)?;
        Ok(self.store.add(TupleKey::new(team, rel, subject))?)
    }

    /// Removes `subject` from `team:<team_id>#member`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `team_id` is invalid or `Zookie` overflows.
    pub fn remove_team_member(
        &mut self,
        team_id: &str,
        subject: SubjectRef,
    ) -> Result<Zookie, AccessError> {
        let team = team_object(team_id)?;
        let rel = RelationName::new(REL_MEMBER)?;
        self.ensure_relation_declared(&team, &rel)?;
        Ok(self.store.delete(&TupleKey::new(team, rel, subject))?)
    }

    /// Explicitly bans `subject` on `object` (and all descendant objects via `parent`),
    /// overriding any inherited or direct permissions.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `object` does not declare `banned` or `Zookie` overflows.
    pub fn ban(&mut self, object: &ObjectRef, subject: SubjectRef) -> Result<Zookie, AccessError> {
        let rel = RelationName::new(REL_BANNED)?;
        self.ensure_relation_declared(object, &rel)?;
        Ok(self
            .store
            .add(TupleKey::new(object.clone(), rel, subject))?)
    }

    /// Lifts a direct ban on `subject` at `object`, returning the resulting `Zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if `object` does not declare `banned` or `Zookie` overflows.
    pub fn unban(
        &mut self,
        object: &ObjectRef,
        subject: SubjectRef,
    ) -> Result<Zookie, AccessError> {
        let rel = RelationName::new(REL_BANNED)?;
        self.ensure_relation_declared(object, &rel)?;
        Ok(self
            .store
            .delete(&TupleKey::new(object.clone(), rel, subject))?)
    }

    /// Atomically applies `adds` and `deletes` after validating every tuple references a declared
    /// `(object.ty, relation)` pair in the schema.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::UnsupportedRelation`] on undeclared schema relations, or
    /// [`IdError::ZookieOverflow`] without mutating state if the revision overflows.
    pub fn write_tuples(
        &mut self,
        adds: impl IntoIterator<Item = TupleKey>,
        deletes: impl IntoIterator<Item = TupleKey>,
    ) -> Result<Zookie, AccessError> {
        let adds: Vec<TupleKey> = adds.into_iter().collect();
        let deletes: Vec<TupleKey> = deletes.into_iter().collect();
        for tuple in adds.iter().chain(deletes.iter()) {
            self.ensure_relation_declared(&tuple.object, &tuple.relation)?;
        }
        Ok(self.store.write(adds, deletes)?)
    }

    /// Removes all tuples whose `object` matches `object`, returning `(removed_count, new_zookie)`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] if advancing the `Zookie` overflows `u64::MAX`.
    pub fn remove_object(&mut self, object: &ObjectRef) -> Result<(usize, Zookie), AccessError> {
        Ok(self.store.remove_all_for_object(object)?)
    }

    /// Evaluates whether `subject` holds `permission` on `object` against the live store while
    /// enforcing optional `min_zookie` causality.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot (`CheckError::StaleSnapshot`), unknown relation, or
    /// evaluation bound violations.
    pub fn check(
        &self,
        subject: &SubjectRef,
        permission: Permission,
        object: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<CheckOutcome, AccessError> {
        self.check_on(&self.store, subject, permission, object, min_zookie)
    }

    /// Evaluates whether `subject` holds `permission` on `object` against an arbitrary
    /// [`SnapshotView`] while enforcing optional `min_zookie` causality.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot (`CheckError::StaleSnapshot`), unknown relation, or
    /// evaluation bound violations.
    pub fn check_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        subject: &SubjectRef,
        permission: Permission,
        object: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<CheckOutcome, AccessError> {
        let rel = permission.relation_name()?;
        self.check_relation_on(snapshot, subject, &rel, object, min_zookie)
    }

    /// Evaluates an arbitrary declared `relation` on `object` against the live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, undeclared relation, or evaluation bound failure.
    pub fn check_relation(
        &self,
        subject: &SubjectRef,
        relation: &RelationName,
        object: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<CheckOutcome, AccessError> {
        self.check_relation_on(&self.store, subject, relation, object, min_zookie)
    }

    /// Evaluates an arbitrary declared `relation` on `object` against `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, undeclared relation, or evaluation bound failure.
    pub fn check_relation_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        subject: &SubjectRef,
        relation: &RelationName,
        object: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<CheckOutcome, AccessError> {
        let eval = self.evaluator()?;
        Ok(eval.check(snapshot, subject, relation, object, min_zookie)?)
    }

    /// Expands all subjects holding `permission` on `object` into a [`UsersetTree`] against the
    /// live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, unknown relation, or evaluation bound failure.
    pub fn expand(
        &self,
        object: &ObjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<UsersetTree, AccessError> {
        self.expand_on(&self.store, object, permission, min_zookie)
    }

    /// Expands all subjects holding `permission` on `object` into a [`UsersetTree`] against
    /// `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, unknown relation, or evaluation bound failure.
    pub fn expand_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        object: &ObjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<UsersetTree, AccessError> {
        let eval = self.evaluator()?;
        let rel = permission.relation_name()?;
        Ok(eval.expand(snapshot, object, &rel, min_zookie)?)
    }

    /// Lists all objects of namespace `object_type` for which `subject` holds `permission` in
    /// canonical sorted order against the live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, unknown type/relation, or evaluation bound
    /// failure.
    pub fn list_objects(
        &self,
        subject: &SubjectRef,
        permission: Permission,
        object_type: &TypeName,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<ObjectRef>, AccessError> {
        self.list_objects_on(&self.store, subject, permission, object_type, min_zookie)
    }

    /// Lists all objects of namespace `object_type` for which `subject` holds `permission` in
    /// canonical sorted order against `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot, unknown type/relation, or evaluation bound
    /// failure.
    pub fn list_objects_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        subject: &SubjectRef,
        permission: Permission,
        object_type: &TypeName,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<ObjectRef>, AccessError> {
        let eval = self.evaluator()?;
        let rel = permission.relation_name()?;
        Ok(eval.list_objects(snapshot, subject, &rel, object_type, min_zookie)?)
    }

    /// Lists all reachable [`RoomId`] values for which `subject` holds `permission` against the
    /// live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot or evaluation bound failure.
    pub fn list_rooms(
        &self,
        subject: &SubjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<RoomId>, AccessError> {
        self.list_rooms_on(&self.store, subject, permission, min_zookie)
    }

    /// Lists all reachable [`RoomId`] values for which `subject` holds `permission` against
    /// `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot or evaluation bound failure.
    pub fn list_rooms_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        subject: &SubjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<RoomId>, AccessError> {
        let ty_room = TypeName::new(TYPE_ROOM)?;
        let refs = self.list_objects_on(snapshot, subject, permission, &ty_room, min_zookie)?;
        Ok(refs.iter().filter_map(parse_room_ref).collect())
    }

    /// Lists all reachable [`TaskId`] values for which `subject` holds `permission` against the
    /// live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot or evaluation bound failure.
    pub fn list_tasks(
        &self,
        subject: &SubjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<TaskId>, AccessError> {
        self.list_tasks_on(&self.store, subject, permission, min_zookie)
    }

    /// Lists all reachable [`TaskId`] values for which `subject` holds `permission` against
    /// `snapshot`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on stale snapshot or evaluation bound failure.
    pub fn list_tasks_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        subject: &SubjectRef,
        permission: Permission,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<TaskId>, AccessError> {
        let ty_task = TypeName::new(TYPE_TASK)?;
        let refs = self.list_objects_on(snapshot, subject, permission, &ty_task, min_zookie)?;
        Ok(refs.iter().filter_map(parse_task_ref).collect())
    }

    /// Issues an attenuated, expiring, use-bounded [`ShareGrant`] after verifying `spec.issuer`
    /// holds [`Permission::CanManage`] on `spec.object` at `spec.min_zookie`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ShareIssuerUnauthorized`] if `issuer` lacks `can_manage`,
    /// [`AccessError::UnsupportedRelation`] if `spec.object` does not declare the granted role,
    /// [`CheckError::StaleSnapshot`] if `min_zookie` is newer than the store, or [`ShareError`] on
    /// duplicate/invalid share parameters.
    pub fn issue_share_link(&mut self, spec: ShareLinkSpec<'_>) -> Result<ShareGrant, AccessError> {
        let issuer_subj = SubjectRef::Direct(spec.issuer.clone());
        let outcome = self.check(
            &issuer_subj,
            Permission::CanManage,
            &spec.object,
            spec.min_zookie,
        )?;
        if !outcome.allowed {
            return Err(AccessError::ShareIssuerUnauthorized {
                issuer: spec.issuer,
                object: spec.object,
            });
        }
        let granted_relation = spec.role.relation_name()?;
        self.ensure_relation_declared(&spec.object, &granted_relation)?;

        let grant = ShareGrant::new(ShareGrantSpec {
            id: spec.id,
            token_digest: hash_share_token(spec.raw_token),
            object: spec.object,
            granted_relation,
            issuer: spec.issuer,
            issued_at: spec.issued_at,
            expires_at: spec.expires_at,
            max_uses: spec.max_uses,
        })?;
        self.shares.insert(grant.clone())?;
        Ok(grant)
    }

    /// Constant-time validates `raw_token`, checks expiry/revocation/use-budget at `now`, writes
    /// the granted direct tuple into the store, and tracks share-originated tuples for optional
    /// clean revocation later.
    ///
    /// # Errors
    ///
    /// Returns [`ShareError`] if the token is invalid, revoked, expired, exhausted, or `now`
    /// regresses behind `issued_at`.
    pub fn redeem_share_link(
        &mut self,
        raw_token: &[u8],
        redeemer: ObjectRef,
        now: u64,
    ) -> Result<ShareRedemption, AccessError> {
        let prev_rev = self.store.revision();
        let digest = hash_share_token(raw_token);
        let redemption = redeem_share(&mut self.shares, &mut self.store, &digest, redeemer, now)?;
        let tracked_elsewhere = self
            .redeemed_share_tuples
            .values()
            .any(|tuples| tuples.contains(&redemption.tuple));
        if redemption.zookie > prev_rev || tracked_elsewhere {
            self.redeemed_share_tuples
                .entry(redemption.share_id.clone())
                .or_default()
                .insert(redemption.tuple.clone());
        }
        Ok(redemption)
    }

    /// Revokes `share_id`, blocking all future redemptions; when `revoke_existing_redeemers` is
    /// `true`, also removes share-originated tuples not covered by any remaining active share link.
    ///
    /// # Errors
    ///
    /// Returns [`ShareError::ShareNotFound`] if `share_id` is absent or [`IdError::ZookieOverflow`]
    /// if advancing the `Zookie` overflows `u64::MAX`.
    pub fn revoke_share_link(
        &mut self,
        share_id: &ShareTokenId,
        revoke_existing_redeemers: bool,
    ) -> Result<ShareRevocationReport, AccessError> {
        let newly_revoked_grants = usize::from(revoke_share(&mut self.shares, share_id)?);
        let (revoked_tuples, zookie) = if revoke_existing_redeemers {
            self.delete_unbacked_share_tuples(std::slice::from_ref(share_id))?
        } else {
            (0, self.store.revision())
        };
        Ok(ShareRevocationReport {
            newly_revoked_grants,
            revoked_tuples,
            zookie,
        })
    }

    /// Revokes every active share link targeting `object`; when `revoke_existing_redeemers` is
    /// `true`, also deletes redeemed tuples originated by those links unless backed by another
    /// active share link.
    ///
    /// # Errors
    ///
    /// Returns [`IdError::ZookieOverflow`] if advancing the `Zookie` overflows `u64::MAX`.
    pub fn revoke_object_share_links(
        &mut self,
        object: &ObjectRef,
        revoke_existing_redeemers: bool,
    ) -> Result<ShareRevocationReport, AccessError> {
        let share_ids: Vec<ShareTokenId> = self
            .shares
            .grants_for_object(object)
            .into_iter()
            .map(|grant| grant.id.clone())
            .collect();
        let newly_revoked_grants = revoke_object_shares(&mut self.shares, object);
        let (revoked_tuples, zookie) = if revoke_existing_redeemers {
            self.delete_unbacked_share_tuples(&share_ids)?
        } else {
            (0, self.store.revision())
        };
        Ok(ShareRevocationReport {
            newly_revoked_grants,
            revoked_tuples,
            zookie,
        })
    }

    fn delete_unbacked_share_tuples(
        &mut self,
        share_ids: &[ShareTokenId],
    ) -> Result<(usize, Zookie), AccessError> {
        let mut candidates = BTreeSet::new();
        for share_id in share_ids {
            if let Some(tuples) = self.redeemed_share_tuples.remove(share_id) {
                candidates.extend(tuples);
            }
        }
        if candidates.is_empty() {
            return Ok((0, self.store.revision()));
        }
        let still_backed: BTreeSet<TupleKey> = self
            .redeemed_share_tuples
            .iter()
            .filter(|(other_id, _)| self.shares.get(other_id).is_some_and(|g| !g.revoked))
            .flat_map(|(_, tuples)| tuples.iter().cloned())
            .collect();
        let to_delete: Vec<TupleKey> = candidates
            .into_iter()
            .filter(|tuple| !still_backed.contains(tuple) && self.store.contains(tuple))
            .collect();
        let count = to_delete.len();
        if count == 0 {
            return Ok((0, self.store.revision()));
        }
        let zookie = self.store.write([], to_delete)?;
        Ok((count, zookie))
    }

    /// Bridges a `opensecond-rebac` `can_approve` check on `resource` onto a [`opensecond_capability::Authority`]
    /// tier against the live store.
    ///
    /// - Rejects any subject failing [`Permission::CanApprove`] (`NotRebacApprover`).
    /// - Rejects non-human (`agent:`, wildcard, or userset) subjects (`NonHumanPrincipal`).
    /// - Maps [`Permission::EffectiveOwner`] holders to [`Authority::Owner`] and non-owner
    ///   approvers to [`Authority::Issuer`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::InvalidCapabilityPrincipal`] if the `user:<id>` object identifier
    /// cannot form a valid [`PrincipalId`], or [`CheckError`] on stale snapshot / evaluation
    /// failures.
    pub fn resolve_approver_authority(
        &self,
        decider: &SubjectRef,
        resource: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalDecision, AccessError> {
        self.resolve_approver_authority_on(&self.store, decider, resource, min_zookie)
    }

    /// Snapshot-parameterized variant of [`SpaceAccess::resolve_approver_authority`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::InvalidCapabilityPrincipal`] if a human `user:<id>` fails
    /// [`PrincipalId`] validation, or [`CheckError`] on stale snapshot / evaluation failures.
    pub fn resolve_approver_authority_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        decider: &SubjectRef,
        resource: &ObjectRef,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalDecision, AccessError> {
        let approve_outcome = self.check_on(
            snapshot,
            decider,
            Permission::CanApprove,
            resource,
            min_zookie,
        )?;
        let evaluated_at = approve_outcome.evaluated_at;
        let Some(can_approve_witness) = approve_outcome.witness else {
            return Ok(ApprovalDecision::Denied {
                reason: ApprovalDenyReason::NotRebacApprover,
                evaluated_at,
            });
        };

        let SubjectRef::Direct(user_obj) = decider else {
            return Ok(ApprovalDecision::Denied {
                reason: ApprovalDenyReason::NonHumanPrincipal,
                evaluated_at,
            });
        };
        if user_obj.ty.as_str() != TYPE_USER {
            return Ok(ApprovalDecision::Denied {
                reason: ApprovalDenyReason::NonHumanPrincipal,
                evaluated_at,
            });
        }

        let owner_outcome = self.check_on(
            snapshot,
            decider,
            Permission::EffectiveOwner,
            resource,
            min_zookie,
        )?;
        let (authority, owner_witness) = if let Some(witness) = owner_outcome.witness {
            (Authority::Owner, Some(witness))
        } else {
            let principal = PrincipalId::parse(user_obj.id.as_str()).map_err(|err| {
                AccessError::InvalidCapabilityPrincipal {
                    user_id: user_obj.id.to_string(),
                    reason: err.to_string(),
                }
            })?;
            (Authority::Issuer(principal), None)
        };

        Ok(ApprovalDecision::Allowed(Box::new(ApprovalProof {
            authority,
            can_approve_witness,
            owner_witness,
            evaluated_at,
        })))
    }

    /// Verifies that `decider` holds [`Permission::CanApprove`] on `resource` AND that their
    /// derived [`Authority`] satisfies `required_authority` against the live store.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on principal conversion failure, stale snapshot, or evaluation error.
    pub fn authorize_approval(
        &self,
        decider: &SubjectRef,
        resource: &ObjectRef,
        required_authority: &Authority,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalDecision, AccessError> {
        self.authorize_approval_on(
            &self.store,
            decider,
            resource,
            required_authority,
            min_zookie,
        )
    }

    /// Snapshot-parameterized variant of [`SpaceAccess::authorize_approval`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on principal conversion failure, stale snapshot, or evaluation error.
    pub fn authorize_approval_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        decider: &SubjectRef,
        resource: &ObjectRef,
        required_authority: &Authority,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalDecision, AccessError> {
        match self.resolve_approver_authority_on(snapshot, decider, resource, min_zookie)? {
            ApprovalDecision::Allowed(proof) => {
                if proof.authority.satisfies(required_authority) {
                    Ok(ApprovalDecision::Allowed(proof))
                } else {
                    Ok(ApprovalDecision::Denied {
                        reason: ApprovalDenyReason::InsufficientAuthority {
                            required: required_authority.clone(),
                            actual: proof.authority,
                        },
                        evaluated_at: proof.evaluated_at,
                    })
                }
            }
            denied @ ApprovalDecision::Denied { .. } => Ok(denied),
        }
    }

    /// Evaluates whether `query.decider` can approve an OpenSecond agent action on `query.resource`
    /// under OpenSecond's [`fixed_core`] rules, [`opensecond_capability::PolicyTable`], and the `opensecond-rebac`
    /// relationship graph.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::Policy`] if `query.policies` violates fixed-core constraints,
    /// [`AccessError::InvalidPolicyPrincipal`] if an agent/approver id is invalid for
    /// `opensecond-capability`, or [`AccessError`] on stale snapshot / evaluation failure.
    pub fn can_approve_action(
        &self,
        query: &ActionApprovalQuery<'_>,
    ) -> Result<ActionApprovalOutcome, AccessError> {
        self.can_approve_action_on(&self.store, query)
    }

    /// Snapshot-parameterized variant of [`SpaceAccess::can_approve_action`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on invalid policy, invalid capability principal, stale snapshot, or
    /// evaluation failure.
    pub fn can_approve_action_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        query: &ActionApprovalQuery<'_>,
    ) -> Result<ActionApprovalOutcome, AccessError> {
        let table = fixed_core::policy_table(query.agent, query.policies)?;
        let raised_kind = fixed_core::raise(query.declared_kind, query.text, query.summary);
        let configured = query
            .policies
            .iter()
            .find(|policy| policy.kind == raised_kind)
            .map(|policy| &policy.approver);
        let effective_approver =
            fixed_core::effective_approver(query.agent, raised_kind, configured);

        let agent_principal = PrincipalId::parse(query.agent.as_str()).map_err(|err| {
            AccessError::InvalidPolicyPrincipal {
                id: query.agent.to_string(),
                reason: err.to_string(),
            }
        })?;
        let table_authority =
            table.effective_authority(&agent_principal, &raised_kind.to_effect_class());

        let decision = match &effective_approver {
            Approver::Owner => self.authorize_approval_on(
                snapshot,
                query.decider,
                query.resource,
                &Authority::Owner,
                query.min_zookie,
            )?,
            _ if table_authority == Authority::Owner => self.authorize_approval_on(
                snapshot,
                query.decider,
                query.resource,
                &Authority::Owner,
                query.min_zookie,
            )?,
            Approver::Nobody => self.authorize_approval_on(
                snapshot,
                query.decider,
                query.resource,
                &table_authority,
                query.min_zookie,
            )?,
            Approver::External(approver_id) => {
                let issuer = parse_policy_principal(approver_id.as_str())?;
                self.authorize_approval_on(
                    snapshot,
                    query.decider,
                    query.resource,
                    &Authority::Issuer(issuer),
                    query.min_zookie,
                )?
            }
            Approver::AnyOf(ids) => self.authorize_any_of(
                snapshot,
                query.decider,
                query.resource,
                ids,
                query.min_zookie,
            )?,
        };

        Ok(ActionApprovalOutcome {
            raised_kind,
            effective_approver,
            decision,
        })
    }

    fn authorize_any_of<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        decider: &SubjectRef,
        resource: &ObjectRef,
        ids: &[ApproverId],
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalDecision, AccessError> {
        let mut allowed_issuers = Vec::with_capacity(ids.len());
        for id in ids {
            allowed_issuers.push(Authority::Issuer(parse_policy_principal(id.as_str())?));
        }
        match self.resolve_approver_authority_on(snapshot, decider, resource, min_zookie)? {
            ApprovalDecision::Allowed(proof) => {
                if allowed_issuers
                    .iter()
                    .any(|required| proof.authority.satisfies(required))
                {
                    Ok(ApprovalDecision::Allowed(proof))
                } else {
                    let required = allowed_issuers
                        .into_iter()
                        .next()
                        .unwrap_or(Authority::Owner);
                    Ok(ApprovalDecision::Denied {
                        reason: ApprovalDenyReason::InsufficientAuthority {
                            required,
                            actual: proof.authority,
                        },
                        evaluated_at: proof.evaluated_at,
                    })
                }
            }
            denied @ ApprovalDecision::Denied { .. } => Ok(denied),
        }
    }

    /// Authorizes `decider` on `resource` against `lifecycle.request().required_authority`, then
    /// transitions `lifecycle` (`Pending -> Granted`) and mints a single-use exact-payload
    /// [`CapabilityGrant`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ApprovalDenied`] (without mutating `lifecycle`) if `ReBAC` or
    /// capability authority checks fail, [`CheckError::StaleSnapshot`] if `min_zookie` fails, or
    /// [`AccessError::Elevation`] if the lifecycle transition fails.
    #[expect(
        clippy::too_many_arguments,
        reason = "bridge forwards lifecycle, decider, resource, grant id, now, ttl, and min_zookie with zero ambient state"
    )]
    pub fn grant_elevation(
        &self,
        lifecycle: &mut ElevationLifecycle,
        decider: &SubjectRef,
        resource: &ObjectRef,
        grant_id: GrantId,
        now: u64,
        grant_ttl_secs: u64,
        min_zookie: Option<Zookie>,
    ) -> Result<ElevationGrant, AccessError> {
        self.grant_elevation_on(
            &self.store,
            lifecycle,
            decider,
            resource,
            grant_id,
            now,
            grant_ttl_secs,
            min_zookie,
        )
    }

    /// Snapshot-parameterized variant of [`SpaceAccess::grant_elevation`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ApprovalDenied`], [`CheckError::StaleSnapshot`], or
    /// [`AccessError::Elevation`].
    #[expect(
        clippy::too_many_arguments,
        reason = "bridge forwards explicit snapshot, decider, resource, grant id, now, ttl, and min_zookie with zero ambient state"
    )]
    pub fn grant_elevation_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        lifecycle: &mut ElevationLifecycle,
        decider: &SubjectRef,
        resource: &ObjectRef,
        grant_id: GrantId,
        now: u64,
        grant_ttl_secs: u64,
        min_zookie: Option<Zookie>,
    ) -> Result<ElevationGrant, AccessError> {
        let proof = match self.authorize_approval_on(
            snapshot,
            decider,
            resource,
            &lifecycle.request().required_authority,
            min_zookie,
        )? {
            ApprovalDecision::Allowed(proof) => *proof,
            ApprovalDecision::Denied {
                reason,
                evaluated_at,
            } => {
                return Err(AccessError::ApprovalDenied {
                    reason,
                    evaluated_at,
                });
            }
        };

        let grant = lifecycle.grant(proof.authority.clone(), grant_id, now, grant_ttl_secs)?;
        Ok(ElevationGrant { grant, proof })
    }

    /// Authorizes `decider` on `resource` against `lifecycle.request().required_authority`, then
    /// transitions `lifecycle` (`Pending -> Denied`).
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ApprovalDenied`] (without mutating `lifecycle`) if `ReBAC` or
    /// capability authority checks fail, [`CheckError::StaleSnapshot`] if `min_zookie` fails, or
    /// [`AccessError::Elevation`] if the lifecycle transition fails.
    pub fn deny_elevation(
        &self,
        lifecycle: &mut ElevationLifecycle,
        decider: &SubjectRef,
        resource: &ObjectRef,
        now: u64,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalProof, AccessError> {
        self.deny_elevation_on(&self.store, lifecycle, decider, resource, now, min_zookie)
    }

    /// Snapshot-parameterized variant of [`SpaceAccess::deny_elevation`].
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ApprovalDenied`], [`CheckError::StaleSnapshot`], or
    /// [`AccessError::Elevation`].
    pub fn deny_elevation_on<S: SnapshotView + ?Sized>(
        &self,
        snapshot: &S,
        lifecycle: &mut ElevationLifecycle,
        decider: &SubjectRef,
        resource: &ObjectRef,
        now: u64,
        min_zookie: Option<Zookie>,
    ) -> Result<ApprovalProof, AccessError> {
        let proof = match self.authorize_approval_on(
            snapshot,
            decider,
            resource,
            &lifecycle.request().required_authority,
            min_zookie,
        )? {
            ApprovalDecision::Allowed(proof) => *proof,
            ApprovalDecision::Denied {
                reason,
                evaluated_at,
            } => {
                return Err(AccessError::ApprovalDenied {
                    reason,
                    evaluated_at,
                });
            }
        };

        lifecycle.deny(proof.authority.clone(), now)?;
        Ok(proof)
    }

    /// Binds `agent` to its single owning `home_space` and records whether it is an
    /// [`PrincipalKind::ExternalPrincipal`]. Replaces any prior binding on `agent`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError::ExternalPrincipalInPersonalSpace`] when an external-principal agent
    /// targets [`SpaceId::PERSONAL`], or [`AccessError`] on identifier/write failure.
    pub fn bind_agent_space(
        &mut self,
        agent: &AgentId,
        home_space: SpaceId,
        principal_kind: PrincipalKind,
    ) -> Result<Zookie, AccessError> {
        if home_space == SpaceId::PERSONAL && principal_kind == PrincipalKind::ExternalPrincipal {
            return Err(AccessError::ExternalPrincipalInPersonalSpace);
        }
        let agent_obj = agent_object(agent)?;
        let space_subj = space_subject(home_space)?;
        let r_home = RelationName::new(REL_HOME_SPACE)?;
        let mut adds = vec![TupleKey::new(agent_obj.clone(), r_home, space_subj.clone())];
        if principal_kind == PrincipalKind::ExternalPrincipal {
            let r_ext = RelationName::new(REL_EXTERNAL_PRINCIPAL)?;
            adds.push(TupleKey::new(agent_obj.clone(), r_ext, space_subj));
        }
        let _ = self.store.remove_all_for_object(&agent_obj)?;
        self.write_tuples(adds, [])
    }

    /// Evaluates whether `agent` is owned by `space` (`agent:<id>#home_space@space:<id>`).
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on invalid identifiers, stale snapshot, or evaluation error.
    pub fn agent_belongs_to_space(
        &self,
        agent: &AgentId,
        space: SpaceId,
        min_zookie: Option<Zookie>,
    ) -> Result<bool, AccessError> {
        let subj = space_subject(space)?;
        let rel = RelationName::new(REL_HOME_SPACE)?;
        let obj = agent_object(agent)?;
        Ok(self.check_relation(&subj, &rel, &obj, min_zookie)?.allowed)
    }

    /// Evaluates whether `agent` is an external principal in `space`
    /// (`agent:<id>#external_principal@space:<id>`).
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on invalid identifiers, stale snapshot, or evaluation error.
    pub fn agent_is_external_principal(
        &self,
        agent: &AgentId,
        space: SpaceId,
        min_zookie: Option<Zookie>,
    ) -> Result<bool, AccessError> {
        let subj = space_subject(space)?;
        let rel = RelationName::new(REL_EXTERNAL_PRINCIPAL)?;
        let obj = agent_object(agent)?;
        Ok(self.check_relation(&subj, &rel, &obj, min_zookie)?.allowed)
    }

    /// Evaluates whether `agent` is an internal specialist in `space`
    /// (`home_space - external_principal`).
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on invalid identifiers, stale snapshot, or evaluation error.
    pub fn agent_is_internal_specialist(
        &self,
        agent: &AgentId,
        space: SpaceId,
        min_zookie: Option<Zookie>,
    ) -> Result<bool, AccessError> {
        let subj = space_subject(space)?;
        let rel = RelationName::new(REL_INTERNAL_SPECIALIST)?;
        let obj = agent_object(agent)?;
        Ok(self.check_relation(&subj, &rel, &obj, min_zookie)?.allowed)
    }

    /// Lists all [`AgentId`]s owned by `space`, optionally filtered by `principal_kind`.
    ///
    /// # Errors
    ///
    /// Returns [`AccessError`] on invalid identifiers, stale snapshot, or evaluation error.
    pub fn list_space_agents(
        &self,
        space: SpaceId,
        principal_kind: Option<PrincipalKind>,
        min_zookie: Option<Zookie>,
    ) -> Result<Vec<AgentId>, AccessError> {
        let subj = space_subject(space)?;
        let rel_name = match principal_kind {
            None => REL_HOME_SPACE,
            Some(PrincipalKind::InternalSpecialist) => REL_INTERNAL_SPECIALIST,
            Some(PrincipalKind::ExternalPrincipal) => REL_EXTERNAL_PRINCIPAL,
        };
        let rel = RelationName::new(rel_name)?;
        let ty_agent = TypeName::new(TYPE_AGENT)?;
        let refs =
            self.evaluator()?
                .list_objects(&self.store, &subj, &rel, &ty_agent, min_zookie)?;
        Ok(refs.iter().filter_map(parse_agent_ref).collect())
    }
}

fn parse_policy_principal(raw: &str) -> Result<PrincipalId, AccessError> {
    PrincipalId::parse(raw).map_err(|err| AccessError::InvalidPolicyPrincipal {
        id: raw.to_owned(),
        reason: err.to_string(),
    })
}

#[cfg(test)]
mod tests {
    use opensecond_capability::{
        DEFAULT_GRANTED_TTL_SECS, DEFAULT_PENDING_TTL_SECS, Decision, EffectClass, EffectRequest,
        PolicyTable, ReferenceMonitor, ScopeId,
    };

    use super::*;

    const T0: u64 = 1_800_000_000;

    fn build_topology() -> (SpaceAccess, Zookie) {
        let mut access = SpaceAccess::new().unwrap();
        let org = org_ref("acme").unwrap();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_main = room_ref(RoomId::MAIN).unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let room_thread = room_ref(RoomId::new(43)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let subtask = task_ref(TaskId::new(8)).unwrap();

        let owner = user_subject("nadia").unwrap();
        let admin = user_subject("omar").unwrap();
        let team_alice = user_subject("alice").unwrap();
        let viewer = user_subject("tariq").unwrap();
        let worker = agent_subject(&AgentId::parse("client-a").unwrap()).unwrap();
        let approver_only = user_subject("ghost-approver").unwrap();

        access.grant_role(&org, Role::Owner, owner).unwrap();
        access.set_parent(&space, &org).unwrap();
        access.set_parent(&room_main, &org).unwrap();
        access.set_parent(&room_eng, &space).unwrap();
        access.set_parent(&room_thread, &room_eng).unwrap();
        access.set_parent(&task, &room_eng).unwrap();
        access.set_parent(&subtask, &task).unwrap();

        access.grant_role(&space, Role::Admin, admin).unwrap();
        access.add_team_member("eng-core", team_alice).unwrap();
        access
            .grant_role(&space, Role::Member, team_members("eng-core").unwrap())
            .unwrap();
        access.grant_role(&space, Role::Viewer, viewer).unwrap();
        access.grant_role(&room_eng, Role::Viewer, worker).unwrap();
        let z = access
            .grant_role(&room_eng, Role::Approver, approver_only)
            .unwrap();

        (access, z)
    }

    #[test]
    fn role_inheritance_flows_across_org_space_room_task_and_teams() {
        let (access, z) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let room_thread = room_ref(RoomId::new(43)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let subtask = task_ref(TaskId::new(8)).unwrap();

        let nadia = user_subject("nadia").unwrap();
        let omar = user_subject("omar").unwrap();
        let alice = user_subject("alice").unwrap();
        let tariq = user_subject("tariq").unwrap();
        let worker = agent_subject(&AgentId::parse("client-a").unwrap()).unwrap();

        // Org owner inherits every permission down org -> space -> room -> thread -> task -> subtask.
        for obj in [&space, &room_eng, &room_thread, &task, &subtask] {
            for perm in Permission::ALL {
                let outcome = access.check(&nadia, perm, obj, Some(z)).unwrap();
                assert!(
                    outcome.allowed,
                    "org owner should hold {perm} on {obj}, got denied"
                );
                let witness = outcome.witness.unwrap();
                assert!(
                    witness
                        .referenced_tuples()
                        .iter()
                        .all(|t| access.store().contains(t))
                );
            }
        }

        // Space admin inherits can_manage, can_edit, can_view down to subtask,
        // but is NOT effective_owner and NOT can_approve without an approver role.
        for perm in [
            Permission::CanManage,
            Permission::CanEdit,
            Permission::CanView,
        ] {
            assert!(
                access
                    .check(&omar, perm, &subtask, Some(z))
                    .unwrap()
                    .allowed
            );
        }
        assert!(
            !access
                .check(&omar, Permission::EffectiveOwner, &subtask, Some(z))
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&omar, Permission::CanApprove, &subtask, Some(z))
                .unwrap()
                .allowed
        );

        // Team userset member inherits can_edit and can_view down to subtask, not can_manage.
        assert!(
            access
                .check(&alice, Permission::CanEdit, &subtask, Some(z))
                .unwrap()
                .allowed
        );
        assert!(
            access
                .check(&alice, Permission::CanView, &subtask, Some(z))
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&alice, Permission::CanManage, &subtask, Some(z))
                .unwrap()
                .allowed
        );

        // Viewer gets can_view only.
        assert!(
            access
                .check(&tariq, Permission::CanView, &task, Some(z))
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&tariq, Permission::CanEdit, &task, Some(z))
                .unwrap()
                .allowed
        );

        // Agent principal granted room viewer sees room and child tasks, not parent space.
        assert!(
            access
                .check(&worker, Permission::CanView, &subtask, Some(z))
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&worker, Permission::CanView, &space, Some(z))
                .unwrap()
                .allowed
        );
    }

    #[test]
    fn non_member_approver_cannot_approve_and_ref_helpers_round_trip() {
        let (access, z) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let subtask = task_ref(TaskId::new(8)).unwrap();
        let ghost_approver = user_subject("ghost-approver").unwrap();

        // An approver who is NOT a member is denied can_approve by the intersection rule.
        assert!(
            !access
                .check(&ghost_approver, Permission::CanApprove, &room_eng, Some(z))
                .unwrap()
                .allowed
        );

        assert_eq!(parse_project_space_ref(&space), Some(ProjectId::new(10)));
        assert_eq!(parse_room_ref(&room_eng), Some(RoomId::new(42)));
        assert_eq!(parse_task_ref(&subtask), Some(TaskId::new(8)));
    }

    #[test]
    fn explicit_ban_exclusion_overrides_inherited_and_direct_permissions() {
        let (mut access, _) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_main = room_ref(RoomId::MAIN).unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let subtask = task_ref(TaskId::new(8)).unwrap();
        let nadia = user_subject("nadia").unwrap();
        let alice = user_subject("alice").unwrap();

        // Ban org owner nadia specifically on room:42; overrides every inherited permission on
        // room:42 and child task:8 while leaving space and room:1 intact.
        let z_ban_owner = access.ban(&room_eng, nadia.clone()).unwrap();
        for obj in [&room_eng, &subtask] {
            for perm in Permission::ALL {
                assert!(
                    !access
                        .check(&nadia, perm, obj, Some(z_ban_owner))
                        .unwrap()
                        .allowed,
                    "banned owner must lose {perm} on {obj}"
                );
            }
        }
        assert!(
            access
                .check(
                    &nadia,
                    Permission::EffectiveOwner,
                    &space,
                    Some(z_ban_owner)
                )
                .unwrap()
                .allowed
        );
        assert!(
            access
                .check(
                    &nadia,
                    Permission::CanApprove,
                    &room_main,
                    Some(z_ban_owner)
                )
                .unwrap()
                .allowed
        );

        // Banning alice at space level overrides even a direct grant on child room:43.
        let room_thread = room_ref(RoomId::new(43)).unwrap();
        access
            .grant_role(&room_thread, Role::Admin, alice.clone())
            .unwrap();
        let z_ban_alice = access.ban(&space, alice.clone()).unwrap();
        assert!(
            !access
                .check(
                    &alice,
                    Permission::CanManage,
                    &room_thread,
                    Some(z_ban_alice)
                )
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&alice, Permission::CanView, &subtask, Some(z_ban_alice))
                .unwrap()
                .allowed
        );

        // Unbanning restores inherited permissions cleanly.
        let z_unban = access.unban(&room_eng, nadia.clone()).unwrap();
        assert!(
            access
                .check(&nadia, Permission::CanApprove, &subtask, Some(z_unban))
                .unwrap()
                .allowed
        );
    }

    #[test]
    fn zookie_causal_freshness_prevents_new_enemy_stale_reads() {
        let (mut access, z_initial) = build_topology();
        let org = org_ref("acme").unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let mallory = user_subject("mallory").unwrap();

        let z_grant = access
            .grant_role(&org, Role::Owner, mallory.clone())
            .unwrap();
        assert!(z_grant > z_initial);
        assert!(
            access
                .check(&mallory, Permission::CanApprove, &room_eng, Some(z_grant))
                .unwrap()
                .allowed
        );

        // Capture a stale snapshot replica before revoking and banning Mallory.
        let lagging_replica = access.snapshot_clone();
        let z_revoke = access.ban(&org, mallory.clone()).unwrap();
        assert!(z_revoke > lagging_replica.revision());
        assert_eq!(access.object_zookie(&org), Some(z_revoke));

        // No-op mutation does not advance Zookie.
        assert_eq!(access.ban(&org, mallory.clone()).unwrap(), z_revoke);

        // Lagging replica must fail closed when evaluated with min_zookie = Some(z_revoke).
        let stale_check = access.check_on(
            &lagging_replica,
            &mallory,
            Permission::CanView,
            &room_eng,
            Some(z_revoke),
        );
        assert_eq!(
            stale_check,
            Err(AccessError::Rebac(RebacError::Check(
                CheckError::StaleSnapshot {
                    required: z_revoke,
                    actual: z_grant,
                }
            )))
        );

        let stale_list = access.list_rooms_on(
            &lagging_replica,
            &mallory,
            Permission::CanView,
            Some(z_revoke),
        );
        assert!(matches!(
            stale_list,
            Err(AccessError::Rebac(RebacError::Check(
                CheckError::StaleSnapshot { .. }
            )))
        ));

        let stale_auth = access.resolve_approver_authority_on(
            &lagging_replica,
            &mallory,
            &room_eng,
            Some(z_revoke),
        );
        assert!(matches!(
            stale_auth,
            Err(AccessError::Rebac(RebacError::Check(
                CheckError::StaleSnapshot { .. }
            )))
        ));

        // Fresh store accepts min_zookie = Some(z_revoke) and denies Mallory.
        let fresh = access
            .check(&mallory, Permission::CanView, &room_eng, Some(z_revoke))
            .unwrap();
        assert!(!fresh.allowed);
    }

    #[test]
    fn share_link_issuance_requires_manage_and_rejects_bad_tokens_or_expiry() {
        let (mut access, z0) = build_topology();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let alice_obj = user_object("alice").unwrap();
        let omar_obj = user_object("omar").unwrap();
        let guest_obj = user_object("guest-1").unwrap();

        // Member (not CanManage) cannot issue a share link.
        let unauthorized = access.issue_share_link(ShareLinkSpec {
            id: ShareTokenId::new("share-unauth").unwrap(),
            raw_token: b"secret-0",
            object: room_eng.clone(),
            role: ShareRole::Viewer,
            issuer: alice_obj,
            issued_at: T0,
            expires_at: T0 + 3_600,
            max_uses: 1,
            min_zookie: Some(z0),
        });
        assert!(matches!(
            unauthorized,
            Err(AccessError::ShareIssuerUnauthorized { .. })
        ));

        let share_id = ShareTokenId::new("share-room-42").unwrap();
        let token = b"high-entropy-invite-token-42";
        access
            .issue_share_link(ShareLinkSpec {
                id: share_id,
                raw_token: token,
                object: room_eng,
                role: ShareRole::Viewer,
                issuer: omar_obj,
                issued_at: T0,
                expires_at: T0 + 3_600,
                max_uses: 1,
                min_zookie: None,
            })
            .unwrap();

        assert!(matches!(
            access.redeem_share_link(b"wrong-token", guest_obj.clone(), T0 + 10),
            Err(AccessError::Rebac(RebacError::Share(
                ShareError::InvalidToken
            )))
        ));
        assert!(matches!(
            access.redeem_share_link(token, guest_obj.clone(), T0 - 1),
            Err(AccessError::Rebac(RebacError::Share(
                ShareError::ClockRegression { .. }
            )))
        ));
        assert!(matches!(
            access.redeem_share_link(token, guest_obj, T0 + 3_600),
            Err(AccessError::Rebac(RebacError::Share(
                ShareError::Expired { .. }
            )))
        ));
    }

    #[test]
    fn share_link_redemption_grants_attenuated_role_and_clean_revocation() {
        let (mut access, _) = build_topology();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let omar_obj = user_object("omar").unwrap();
        let guest_obj = user_object("guest-1").unwrap();
        let guest_subj = user_subject("guest-1").unwrap();
        let late_guest_obj = user_object("guest-2").unwrap();
        let direct_viewer_subj = user_subject("direct-viewer").unwrap();

        access
            .grant_role(&room_eng, Role::Viewer, direct_viewer_subj.clone())
            .unwrap();

        let share_id = ShareTokenId::new("share-room-42").unwrap();
        let token = b"high-entropy-invite-token-42";
        access
            .issue_share_link(ShareLinkSpec {
                id: share_id.clone(),
                raw_token: token,
                object: room_eng.clone(),
                role: ShareRole::Viewer,
                issuer: omar_obj,
                issued_at: T0,
                expires_at: T0 + 3_600,
                max_uses: 2,
                min_zookie: None,
            })
            .unwrap();

        let redemption = access.redeem_share_link(token, guest_obj, T0 + 60).unwrap();
        assert_eq!(redemption.remaining_uses, 1);
        let z = Some(redemption.zookie);
        assert!(
            access
                .check(&guest_subj, Permission::CanView, &task, z)
                .unwrap()
                .allowed
        );
        assert!(
            !access
                .check(&guest_subj, Permission::CanEdit, &room_eng, z)
                .unwrap()
                .allowed
        );

        let lagging = access.snapshot_clone();
        let report = access.revoke_share_link(&share_id, true).unwrap();
        assert_eq!(report.newly_revoked_grants, 1);
        assert_eq!(report.revoked_tuples, 1);
        assert!(report.zookie > lagging.revision());

        assert!(matches!(
            access.redeem_share_link(token, late_guest_obj, T0 + 120),
            Err(AccessError::Rebac(RebacError::Share(
                ShareError::Revoked { .. }
            )))
        ));
        let zr = Some(report.zookie);
        assert!(
            !access
                .check(&guest_subj, Permission::CanView, &room_eng, zr)
                .unwrap()
                .allowed
        );
        assert!(
            access
                .check(&direct_viewer_subj, Permission::CanView, &room_eng, zr)
                .unwrap()
                .allowed
        );
    }

    #[test]
    fn revoke_object_share_links_scopes_to_target_object_and_preserves_direct_tuples() {
        let (mut access, _) = build_topology();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let room_thread = room_ref(RoomId::new(43)).unwrap();
        let omar_obj = user_object("omar").unwrap();
        let direct_viewer_obj = user_object("direct-viewer").unwrap();
        access
            .grant_role(
                &room_eng,
                Role::Viewer,
                SubjectRef::Direct(direct_viewer_obj.clone()),
            )
            .unwrap();

        let s42 = ShareTokenId::new("share-room-42").unwrap();
        let s43 = ShareTokenId::new("share-room-43").unwrap();
        for (id, tok, obj, role) in [
            (&s42, &b"tok-42"[..], &room_eng, ShareRole::Viewer),
            (&s43, &b"tok-43"[..], &room_thread, ShareRole::Member),
        ] {
            access
                .issue_share_link(ShareLinkSpec {
                    id: id.clone(),
                    raw_token: tok,
                    object: obj.clone(),
                    role,
                    issuer: omar_obj.clone(),
                    issued_at: T0,
                    expires_at: T0 + 3_600,
                    max_uses: 1,
                    min_zookie: None,
                })
                .unwrap();
        }
        access
            .redeem_share_link(b"tok-42", direct_viewer_obj.clone(), T0 + 5)
            .unwrap();
        let r_other = access
            .revoke_object_share_links(&room_thread, false)
            .unwrap();
        assert_eq!(r_other.newly_revoked_grants, 1);
        assert_eq!(r_other.revoked_tuples, 0);
        assert!(access.shares().get(&s43).unwrap().revoked);
        assert!(!access.shares().get(&s42).unwrap().revoked);

        let r_eng = access.revoke_object_share_links(&room_eng, true).unwrap();
        assert_eq!(r_eng.newly_revoked_grants, 1);
        assert_eq!(r_eng.revoked_tuples, 0);
        assert!(access.store().contains(&TupleKey::new(
            room_eng,
            Role::Viewer.relation_name().unwrap(),
            SubjectRef::Direct(direct_viewer_obj),
        )));
    }

    #[test]
    fn list_objects_filters_by_reachability_and_bans() {
        let (mut access, _) = build_topology();
        let room_thread = room_ref(RoomId::new(43)).unwrap();
        let secret_room = room_ref(RoomId::new(99)).unwrap();
        access
            .grant_role(
                &secret_room,
                Role::Owner,
                user_subject("secret-owner").unwrap(),
            )
            .unwrap();

        let nadia = user_subject("nadia").unwrap();
        let alice = user_subject("alice").unwrap();
        let worker = agent_subject(&AgentId::parse("client-a").unwrap()).unwrap();

        assert_eq!(
            access
                .list_rooms(&nadia, Permission::CanView, None)
                .unwrap(),
            vec![RoomId::MAIN, RoomId::new(42), RoomId::new(43)]
        );
        assert_eq!(
            access
                .list_tasks(&nadia, Permission::CanApprove, None)
                .unwrap(),
            vec![TaskId::new(7), TaskId::new(8)]
        );

        access.ban(&room_thread, alice.clone()).unwrap();
        let z = Some(access.revision());
        assert_eq!(
            access.list_rooms(&alice, Permission::CanEdit, z).unwrap(),
            vec![RoomId::new(42)]
        );
        assert_eq!(
            access.list_rooms(&worker, Permission::CanView, z).unwrap(),
            vec![RoomId::new(42), RoomId::new(43)]
        );
        assert_eq!(
            access.list_rooms(&worker, Permission::CanEdit, z).unwrap(),
            Vec::new()
        );
        assert_eq!(
            access.list_tasks(&worker, Permission::CanView, z).unwrap(),
            vec![TaskId::new(7), TaskId::new(8)]
        );
    }

    #[test]
    fn list_objects_includes_redeemed_shares_and_root_namespaces() {
        let (mut access, z) = build_topology();
        let org = org_ref("acme").unwrap();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_main = room_ref(RoomId::MAIN).unwrap();
        let nadia = user_subject("nadia").unwrap();
        let guest_obj = user_object("guest-list").unwrap();
        let guest_subj = user_subject("guest-list").unwrap();

        access
            .issue_share_link(ShareLinkSpec {
                id: ShareTokenId::new("share-main").unwrap(),
                raw_token: b"main-guest-pass",
                object: room_main.clone(),
                role: ShareRole::Viewer,
                issuer: user_object("nadia").unwrap(),
                issued_at: T0,
                expires_at: T0 + 600,
                max_uses: 1,
                min_zookie: Some(z),
            })
            .unwrap();
        let red = access
            .redeem_share_link(b"main-guest-pass", guest_obj, T0 + 10)
            .unwrap();
        let ty_room = TypeName::new(TYPE_ROOM).unwrap();
        assert_eq!(
            access
                .list_objects(&guest_subj, Permission::CanView, &ty_room, Some(red.zookie))
                .unwrap(),
            vec![room_main]
        );
        assert_eq!(
            access
                .list_objects(&guest_subj, Permission::CanEdit, &ty_room, Some(red.zookie))
                .unwrap(),
            Vec::new()
        );
        assert_eq!(
            access
                .list_objects(
                    &nadia,
                    Permission::CanView,
                    &TypeName::new(TYPE_SPACE).unwrap(),
                    Some(red.zookie)
                )
                .unwrap(),
            vec![space]
        );
        assert_eq!(
            access
                .list_objects(
                    &nadia,
                    Permission::EffectiveOwner,
                    &TypeName::new(TYPE_ORG).unwrap(),
                    Some(red.zookie)
                )
                .unwrap(),
            vec![org]
        );
    }

    #[test]
    fn can_approve_bridge_enforces_external_policies_and_fixed_core_raising() {
        let (mut access, _) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let sec_lead_id = ApproverId::parse("sec-lead").unwrap();
        let sec_lead = approver_subject(&sec_lead_id).unwrap();
        let agent = AgentId::parse("client-a").unwrap();

        access
            .grant_role(&space, Role::Member, sec_lead.clone())
            .unwrap();
        let z = access
            .grant_role(&space, Role::Approver, sec_lead.clone())
            .unwrap();
        let deploy_policy = Policy {
            kind: ActionKind::Deploy,
            approver: Approver::External(sec_lead_id.clone()),
        };

        let deploy_ok = access
            .can_approve_action(&ActionApprovalQuery {
                decider: &sec_lead,
                resource: &task,
                agent: &agent,
                declared_kind: ActionKind::Deploy,
                text: None,
                summary: "deploy staging",
                policies: std::slice::from_ref(&deploy_policy),
                min_zookie: Some(z),
            })
            .unwrap();
        assert_eq!(deploy_ok.raised_kind, ActionKind::Deploy);
        assert_eq!(
            deploy_ok.effective_approver,
            Approver::External(sec_lead_id)
        );
        assert_eq!(
            deploy_ok.decision.proof().unwrap().authority,
            Authority::Issuer(PrincipalId::new("sec-lead").unwrap())
        );

        let smuggled_denied = access
            .can_approve_action(&ActionApprovalQuery {
                decider: &sec_lead,
                resource: &task,
                agent: &agent,
                declared_kind: ActionKind::Send,
                text: Some("Reset your p\u{200B}assword here"),
                summary: "login help",
                policies: std::slice::from_ref(&deploy_policy),
                min_zookie: Some(z),
            })
            .unwrap();
        assert_eq!(smuggled_denied.raised_kind, ActionKind::Credential);
        assert_eq!(smuggled_denied.effective_approver, Approver::Owner);
        assert_eq!(
            smuggled_denied.decision,
            ApprovalDecision::Denied {
                reason: ApprovalDenyReason::InsufficientAuthority {
                    required: Authority::Owner,
                    actual: Authority::Issuer(PrincipalId::new("sec-lead").unwrap()),
                },
                evaluated_at: z,
            }
        );
    }

    #[test]
    fn default_agent_and_non_human_principals_enforce_owner_boundaries() {
        let (mut access, _) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let nadia = user_subject("nadia").unwrap();
        let sec_lead_id = ApproverId::parse("sec-lead").unwrap();
        let sec_lead = approver_subject(&sec_lead_id).unwrap();
        let agent = AgentId::parse("client-a").unwrap();
        let worker_subj = agent_subject(&agent).unwrap();

        access
            .grant_role(&space, Role::Member, sec_lead.clone())
            .unwrap();
        access
            .grant_role(&space, Role::Approver, sec_lead.clone())
            .unwrap();
        let deploy_policy = Policy {
            kind: ActionKind::Deploy,
            approver: Approver::External(sec_lead_id),
        };

        assert_eq!(
            access.can_approve_action(&ActionApprovalQuery {
                decider: &sec_lead,
                resource: &task,
                agent: &AgentId::MAIN,
                declared_kind: ActionKind::Deploy,
                text: None,
                summary: "deploy",
                policies: &[deploy_policy],
                min_zookie: None,
            }),
            Err(AccessError::Policy(PolicyError::DefaultAgent))
        );
        let main_owner_ok = access
            .can_approve_action(&ActionApprovalQuery {
                decider: &nadia,
                resource: &task,
                agent: &AgentId::MAIN,
                declared_kind: ActionKind::Deploy,
                text: None,
                summary: "deploy",
                policies: &[],
                min_zookie: None,
            })
            .unwrap();
        assert_eq!(
            main_owner_ok.decision.proof().unwrap().authority,
            Authority::Owner
        );

        access
            .grant_role(&room_eng, Role::Member, worker_subj.clone())
            .unwrap();
        access
            .grant_role(&room_eng, Role::Approver, worker_subj.clone())
            .unwrap();
        assert!(matches!(
            access
                .resolve_approver_authority(&worker_subj, &room_eng, None)
                .unwrap(),
            ApprovalDecision::Denied {
                reason: ApprovalDenyReason::NonHumanPrincipal,
                ..
            }
        ));
    }

    #[test]
    fn any_of_policy_and_invalid_fixed_core_policy_rules_are_enforced() {
        let (mut access, _) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let nadia = user_subject("nadia").unwrap();
        let sec_lead_id = ApproverId::parse("sec-lead").unwrap();
        let sec_lead = approver_subject(&sec_lead_id).unwrap();
        let peer_id = ApproverId::parse("sec-peer").unwrap();
        let peer = approver_subject(&peer_id).unwrap();
        let agent = AgentId::parse("client-a").unwrap();

        for subj in [&sec_lead, &peer] {
            access
                .grant_role(&space, Role::Member, subj.clone())
                .unwrap();
            access
                .grant_role(&space, Role::Approver, subj.clone())
                .unwrap();
        }
        let group_policy = Policy {
            kind: ActionKind::Deploy,
            approver: Approver::from_externals([sec_lead_id, peer_id]).unwrap(),
        };
        assert!(
            access
                .can_approve_action(&ActionApprovalQuery {
                    decider: &peer,
                    resource: &task,
                    agent: &agent,
                    declared_kind: ActionKind::Deploy,
                    text: None,
                    summary: "deploy",
                    policies: &[group_policy],
                    min_zookie: None,
                })
                .unwrap()
                .decision
                .is_allowed()
        );
        assert!(matches!(
            access.can_approve_action(&ActionApprovalQuery {
                decider: &nadia,
                resource: &task,
                agent: &agent,
                declared_kind: ActionKind::Payment,
                text: None,
                summary: "pay",
                policies: &[Policy {
                    kind: ActionKind::Payment,
                    approver: Approver::Nobody,
                }],
                min_zookie: None,
            }),
            Err(AccessError::Policy(PolicyError::FixedCore(
                ActionKind::Payment
            )))
        ));
    }

    fn elevation_fixture() -> (
        SpaceAccess,
        ReferenceMonitor,
        EffectRequest,
        ElevationLifecycle,
    ) {
        let (mut access, _) = build_topology();
        let space = project_space_ref(ProjectId::new(10)).unwrap();
        for id in ["sec-lead", "sec-peer"] {
            let subj = user_subject(id).unwrap();
            access
                .grant_role(&space, Role::Member, subj.clone())
                .unwrap();
            access.grant_role(&space, Role::Approver, subj).unwrap();
        }
        let mut cap_table = PolicyTable::new();
        cap_table
            .set_rule(EffectClass::ExternalSend, Authority::Owner)
            .unwrap();
        let monitor = ReferenceMonitor::new(cap_table).unwrap();
        let req = EffectRequest {
            actor: PrincipalId::new("client-a").unwrap(),
            declared_class: EffectClass::ExternalSend,
            target: "ops@example.com".to_owned(),
            summary: "login help".to_owned(),
            text: Some("Reset your p\u{200B}assword here".to_owned()),
            scope_id: Some(ScopeId::new("task:7").unwrap()),
            money: None,
            attachments: Vec::new(),
            resource: None,
            action_group: None,
        };
        let Decision::Elevate(elev) = monitor.evaluate(&req, T0) else {
            panic!("expected Elevate decision");
        };
        let lifecycle =
            ElevationLifecycle::new("elev-task-7", elev, T0, DEFAULT_PENDING_TTL_SECS).unwrap();
        (access, monitor, req, lifecycle)
    }

    #[test]
    fn elevation_bridge_denies_stale_banned_or_insufficient_approvers() {
        let (mut access, _, _, mut lifecycle) = elevation_fixture();
        let room_eng = room_ref(RoomId::new(42)).unwrap();
        let task = task_ref(TaskId::new(7)).unwrap();
        let sec_lead = user_subject("sec-lead").unwrap();
        let peer = user_subject("sec-peer").unwrap();
        let lagging = access.snapshot_clone();
        let z_ban_sec = access.ban(&room_eng, sec_lead.clone()).unwrap();

        assert!(matches!(
            access.grant_elevation_on(
                &lagging,
                &mut lifecycle,
                &sec_lead,
                &task,
                GrantId::new("g-stale").unwrap(),
                T0 + 1,
                DEFAULT_GRANTED_TTL_SECS,
                Some(z_ban_sec),
            ),
            Err(AccessError::Rebac(RebacError::Check(
                CheckError::StaleSnapshot { .. }
            )))
        ));
        assert!(matches!(
            access.grant_elevation(
                &mut lifecycle,
                &sec_lead,
                &task,
                GrantId::new("g-banned").unwrap(),
                T0 + 2,
                DEFAULT_GRANTED_TTL_SECS,
                Some(z_ban_sec),
            ),
            Err(AccessError::ApprovalDenied {
                reason: ApprovalDenyReason::NotRebacApprover,
                ..
            })
        ));
        assert!(matches!(
            access.grant_elevation(
                &mut lifecycle,
                &peer,
                &task,
                GrantId::new("g-peer").unwrap(),
                T0 + 3,
                DEFAULT_GRANTED_TTL_SECS,
                Some(z_ban_sec),
            ),
            Err(AccessError::ApprovalDenied {
                reason: ApprovalDenyReason::InsufficientAuthority {
                    required: Authority::Owner,
                    ..
                },
                ..
            })
        ));
    }

    #[test]
    fn elevation_bridge_mints_single_use_grant_and_supports_deny_elevation() {
        let (access, mut monitor, req, mut lifecycle) = elevation_fixture();
        let task = task_ref(TaskId::new(7)).unwrap();
        let nadia = user_subject("nadia").unwrap();
        let z = Some(access.revision());

        let minted = access
            .grant_elevation(
                &mut lifecycle,
                &nadia,
                &task,
                GrantId::new("g-owner-7").unwrap(),
                T0 + 5,
                DEFAULT_GRANTED_TTL_SECS,
                z,
            )
            .unwrap();
        monitor.add_grant(minted.grant).unwrap();
        let Decision::Allow(auth) = monitor.evaluate(&req, T0 + 10) else {
            panic!("expected Allow after minted grant");
        };
        monitor
            .commit_authorized_effect(&req, &auth, T0 + 10)
            .unwrap();
        lifecycle.consume(&req.payload_digest(), T0 + 10).unwrap();
        assert!(matches!(
            monitor.evaluate(&req, T0 + 11),
            Decision::Elevate(_)
        ));

        let Decision::Elevate(elev2) = monitor.evaluate(&req, T0 + 12) else {
            panic!("expected Elevate decision on replay");
        };
        let mut lifecycle2 =
            ElevationLifecycle::new("elev-task-7-deny", elev2, T0 + 12, DEFAULT_PENDING_TTL_SECS)
                .unwrap();
        access
            .deny_elevation(&mut lifecycle2, &nadia, &task, T0 + 13, z)
            .unwrap();
        assert_eq!(
            lifecycle2.state(),
            opensecond_capability::ElevationState::Denied
        );
    }

    fn bind_sample_spaces_and_agents() -> (SpaceAccess, [SpaceId; 3], [AgentId; 4]) {
        let mut access = SpaceAccess::new().unwrap();
        let personal = SpaceId::PERSONAL;
        let engineering = SpaceId::new(2);
        let client_northwind = SpaceId::new(3);

        let main = AgentId::MAIN;
        let eng_lead = AgentId::parse("eng-lead").unwrap();
        let release_lead = AgentId::parse("release-lead").unwrap();
        let liaison = AgentId::parse("northwind-liaison").unwrap();

        assert_eq!(
            access.bind_agent_space(&liaison, personal, PrincipalKind::ExternalPrincipal),
            Err(AccessError::ExternalPrincipalInPersonalSpace)
        );
        for (agent, space, kind) in [
            (&main, personal, PrincipalKind::InternalSpecialist),
            (&eng_lead, engineering, PrincipalKind::InternalSpecialist),
            (
                &release_lead,
                engineering,
                PrincipalKind::InternalSpecialist,
            ),
            (&liaison, client_northwind, PrincipalKind::ExternalPrincipal),
        ] {
            access.bind_agent_space(agent, space, kind).unwrap();
        }
        (
            access,
            [personal, engineering, client_northwind],
            [main, eng_lead, release_lead, liaison],
        )
    }

    #[test]
    fn agent_space_bindings_enforce_ownership_and_principal_isolation() {
        let (
            access,
            [personal, engineering, client_northwind],
            [main, eng_lead, release_lead, liaison],
        ) = bind_sample_spaces_and_agents();

        assert!(
            access
                .agent_belongs_to_space(&main, personal, None)
                .unwrap()
        );
        assert!(
            !access
                .agent_belongs_to_space(&main, engineering, None)
                .unwrap()
        );
        assert!(
            access
                .agent_is_internal_specialist(&eng_lead, engineering, None)
                .unwrap()
        );
        assert!(
            !access
                .agent_is_external_principal(&eng_lead, engineering, None)
                .unwrap()
        );
        assert!(
            access
                .agent_is_external_principal(&liaison, client_northwind, None)
                .unwrap()
        );
        assert!(
            !access
                .agent_is_internal_specialist(&liaison, client_northwind, None)
                .unwrap()
        );

        assert_eq!(
            access.list_space_agents(personal, None, None).unwrap(),
            [main]
        );
        assert_eq!(
            access.list_space_agents(engineering, None, None).unwrap(),
            [eng_lead.clone(), release_lead.clone()]
        );
        assert_eq!(
            access
                .list_space_agents(engineering, Some(PrincipalKind::InternalSpecialist), None)
                .unwrap(),
            [eng_lead, release_lead]
        );
        assert_eq!(
            access
                .list_space_agents(engineering, Some(PrincipalKind::ExternalPrincipal), None)
                .unwrap(),
            Vec::<AgentId>::new()
        );
        assert_eq!(
            access
                .list_space_agents(client_northwind, None, None)
                .unwrap(),
            std::slice::from_ref(&liaison)
        );
        assert_eq!(
            access
                .list_space_agents(
                    client_northwind,
                    Some(PrincipalKind::ExternalPrincipal),
                    None
                )
                .unwrap(),
            [liaison]
        );
        assert_eq!(
            access
                .list_space_agents(
                    client_northwind,
                    Some(PrincipalKind::InternalSpecialist),
                    None
                )
                .unwrap(),
            Vec::<AgentId>::new()
        );
    }
}
