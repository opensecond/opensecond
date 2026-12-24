//! The fixed core: what no configuration can loosen.
//!
//! - A fixed-core kind ([`ActionKind::is_fixed_core`]) is the owner's, whatever a policy says.
//!   A policy naming anyone else, or nobody, for one is refused when written
//!   ([`check_policy`]) and ignored if it is in the table anyway ([`effective_approver`]).
//! - A request is classified by its words too ([`raise`]): an outward step whose text or
//!   summary is about money, a credential, a secret or account security is raised to the
//!   matching fixed-core kind. The words are the guard rails' own
//!   ([`crate::guard::hard_words`]), plus the words for secrets and the money words (a
//!   subscription, a top-up, a transfer, an amount) only approvals need.
//! - The default agent's every approval is the owner's.
//!
//! A request is made in this order: [`raise`] the kind the agent asked for, look up the agent's
//! policy for the raised kind, then [`effective_approver`].

use std::collections::HashSet;

use opensecond_capability::{Authority, PolicyTable, PrincipalId, raise_effect_parts};

use super::approver::Approver;
use super::kind::ActionKind;
use crate::agents::AgentId;
use crate::guard::hard_words;

/// Whether `kind` is the fixed core's.
#[must_use]
pub const fn is_fixed_core(kind: ActionKind) -> bool {
    kind.is_fixed_core()
}

/// The kind a request is for once its words are read: `kind` itself, or the fixed-core kind
/// its `text` or `summary` is about.
///
/// Only the outward kinds whose words are what goes out are raised: `post`, `send`, `create`
/// and `other`. A merge's or deploy's summary describes code, and code is often about
/// payments or passwords without moving money or handing one over; the fixed core reaches
/// those through the tools and the guard rails instead. A fixed-core kind stays as it is.
///
/// ```
/// use opensecond_core::approvals::ActionKind;
/// use opensecond_core::approvals::fixed_core::raise;
///
/// assert_eq!(raise(ActionKind::Post, Some("Our new pricing page"), "a post"), ActionKind::Post);
/// assert_eq!(
///     raise(ActionKind::Post, Some("Reset your password here"), "a post"),
///     ActionKind::Credential
/// );
/// ```
#[must_use]
pub fn raise(kind: ActionKind, text: Option<&str>, summary: &str) -> ActionKind {
    if !matches!(
        kind,
        ActionKind::Post | ActionKind::Send | ActionKind::Create | ActionKind::Other
    ) {
        return kind;
    }
    let declared = kind.to_effect_class();
    let raised = raise_effect_parts(&declared, text, summary, false);
    ActionKind::from_effect_class(&raised).unwrap_or(kind)
}

fn principal_of(agent: &AgentId) -> Option<PrincipalId> {
    PrincipalId::parse(agent.as_str()).ok()
}

fn authority_of(approver: &Approver) -> Option<Authority> {
    match approver {
        Approver::Owner => Some(Authority::Owner),
        Approver::Nobody => Some(Authority::Autonomous),
        Approver::External(id) => PrincipalId::parse(id.as_str()).ok().map(Authority::Issuer),
        Approver::AnyOf(ids) => ids
            .first()
            .and_then(|id| PrincipalId::parse(id.as_str()).ok())
            .map(Authority::Issuer),
    }
}

/// Builds a validated [`opensecond_capability::PolicyTable`] for `agent` from `policies`, locking
/// the default agent (`main`) to [`Authority::Owner`] and preserving all fixed-core floors.
///
/// # Errors
///
/// [`PolicyError`] if any policy violates fixed-core, default-agent, or uniqueness rules.
pub fn policy_table(agent: &AgentId, policies: &[Policy]) -> Result<PolicyTable, PolicyError> {
    validate_policies(agent, policies)?;
    let mut table = PolicyTable::new();
    if let Some(main_principal) = principal_of(&AgentId::MAIN) {
        table.lock_principal_to_owner(main_principal);
    }
    for policy in policies {
        let Some(authority) = authority_of(&policy.approver) else {
            return Err(PolicyError::FixedCore(policy.kind));
        };
        table
            .set_rule(policy.kind.to_effect_class(), authority)
            .map_err(|err| match err {
                opensecond_capability::PolicyError::DuplicateEffect(_) => {
                    PolicyError::Duplicate(policy.kind)
                }
                _ => PolicyError::FixedCore(policy.kind),
            })?;
    }
    Ok(table)
}

/// Who approves `kind` for `agent`, given the `policy` its table names (none: no row).
///
/// The fixed core and the default agent are always the owner's; no policy is the owner's too.
///
/// ```
/// use opensecond_core::agents::AgentId;
/// use opensecond_core::approvals::fixed_core::effective_approver;
/// use opensecond_core::approvals::{ActionKind, Approver};
///
/// let agent = AgentId::parse("client-a").unwrap();
/// assert_eq!(effective_approver(&agent, ActionKind::Post, Some(&Approver::Nobody)), Approver::Nobody);
/// assert_eq!(effective_approver(&agent, ActionKind::Payment, Some(&Approver::Nobody)), Approver::Owner);
/// assert_eq!(effective_approver(&agent, ActionKind::Post, None), Approver::Owner);
/// ```
#[must_use]
pub fn effective_approver(
    agent: &AgentId,
    kind: ActionKind,
    policy: Option<&Approver>,
) -> Approver {
    let Some(approver) = policy else {
        return Approver::Owner;
    };
    if kind.is_fixed_core() || agent.is_main() {
        return Approver::Owner;
    }
    let Some(principal) = principal_of(agent) else {
        return Approver::Owner;
    };
    let Some(authority) = authority_of(approver) else {
        return Approver::Owner;
    };
    let mut table = PolicyTable::new();
    if let Some(main_principal) = principal_of(&AgentId::MAIN) {
        table.lock_principal_to_owner(main_principal);
    }
    let effect = kind.to_effect_class();
    if table.set_rule(effect.clone(), authority).is_err() {
        return Approver::Owner;
    }
    if table.effective_authority(&principal, &effect) == Authority::Owner {
        Approver::Owner
    } else {
        approver.clone()
    }
}

/// Resolves who approves an outward action triggered by a cross-Space Guest: NEVER routes to the
/// host server's [`Approver::Owner`]. Requires an explicit external guest owner/approver (returning
/// `Err("guest_owner_approver_required")` when none is configured).
///
/// # Errors
///
/// `"guest_owner_approver_required"` when no external guest owner approver is configured.
pub fn effective_approver_for_guest(
    kind: ActionKind,
    policy: Option<&Approver>,
    guest_owner_approver: Option<&Approver>,
) -> Result<Approver, &'static str> {
    let external_owner = guest_owner_approver
        .filter(|a| matches!(a, Approver::External(_) | Approver::AnyOf(_)))
        .cloned();
    if kind.is_fixed_core() {
        return external_owner.ok_or("guest_owner_approver_required");
    }
    match policy {
        Some(a @ (Approver::External(_) | Approver::AnyOf(_) | Approver::Nobody)) => Ok(a.clone()),
        Some(Approver::Owner) | None => external_owner.ok_or("guest_owner_approver_required"),
    }
}

/// One row of an agent's policies: who approves one kind of action.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Policy {
    /// The kind of action.
    pub kind: ActionKind,
    /// Who approves it.
    pub approver: Approver,
}

/// Why a policy can't be written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PolicyError {
    /// A fixed-core kind given to anyone but the owner.
    #[error("{0} is the fixed core's: only the owner approves it")]
    FixedCore(ActionKind),
    /// A policy for the default agent naming anyone but the owner.
    #[error("the default agent's every approval is the owner's")]
    DefaultAgent,
    /// Two policies for one kind.
    #[error("{0} has two policies")]
    Duplicate(ActionKind),
}

/// Checks one policy of `agent`'s: a fixed-core kind, or any kind of the default agent's,
/// names the owner.
///
/// # Errors
///
/// [`PolicyError::FixedCore`] or [`PolicyError::DefaultAgent`].
pub fn check_policy(agent: &AgentId, policy: &Policy) -> Result<(), PolicyError> {
    if policy.approver == Approver::Owner {
        return Ok(());
    }
    if policy.kind.is_fixed_core() {
        return Err(PolicyError::FixedCore(policy.kind));
    }
    if agent.is_main() {
        return Err(PolicyError::DefaultAgent);
    }
    let Some(authority) = authority_of(&policy.approver) else {
        return Err(PolicyError::FixedCore(policy.kind));
    };
    let mut table = PolicyTable::new();
    table
        .set_rule(policy.kind.to_effect_class(), authority)
        .map_err(|_| PolicyError::FixedCore(policy.kind))?;
    Ok(())
}

/// Checks `agent`'s whole list of policies: each one, and one per kind.
///
/// # Errors
///
/// As [`check_policy`], or [`PolicyError::Duplicate`].
pub fn validate_policies(agent: &AgentId, policies: &[Policy]) -> Result<(), PolicyError> {
    let mut seen = HashSet::new();
    for policy in policies {
        check_policy(agent, policy)?;
        if !seen.insert(policy.kind) {
            return Err(PolicyError::Duplicate(policy.kind));
        }
    }
    Ok(())
}

/// Every pattern here compiles.
#[must_use]
pub fn patterns_compile() -> bool {
    hard_words::patterns_compile()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approvals::ApproverId;

    fn agent() -> AgentId {
        AgentId::parse("client-a").unwrap()
    }

    fn external() -> Approver {
        Approver::External(ApproverId::parse("example-lead").unwrap())
    }

    #[test]
    fn patterns_compile_here() {
        assert!(patterns_compile());
    }

    #[test]
    fn a_post_about_money_or_secrets_is_raised() {
        let cases = [
            ("Pay the hosting invoice today", ActionKind::Payment),
            ("Buy the ad credits", ActionKind::Payment),
            ("The password is in the vault", ActionKind::Credential),
            ("Your one-time code is 123456", ActionKind::Credential),
            (
                "Turn on two-factor for the team",
                ActionKind::AccountSecurity,
            ),
            (
                "Close my account at the registrar",
                ActionKind::AccountSecurity,
            ),
            ("Here is the API key for staging", ActionKind::Secret),
            ("Rotate the SSH keys", ActionKind::Secret),
            (
                "Subscribe the workspace to the Pro plan",
                ActionKind::Payment,
            ),
            ("Top up the ad account with $500", ActionKind::Payment),
            ("Transfer €2,000 to the supplier", ActionKind::Payment),
            ("Renew the domain for 3 years", ActionKind::Payment),
            ("Charge the client's card", ActionKind::Payment),
            ("Send them 1,200 EUR by Friday", ActionKind::Payment),
            ("A refund for the order", ActionKind::Payment),
        ];
        for (text, raised) in cases {
            for kind in [
                ActionKind::Post,
                ActionKind::Send,
                ActionKind::Create,
                ActionKind::Other,
            ] {
                assert_eq!(
                    raise(kind, Some(text), "an update"),
                    raised,
                    "{kind}: {text}"
                );
            }
        }
    }

    #[test]
    fn the_summary_raises_too() {
        assert_eq!(
            raise(ActionKind::Post, Some("See you there"), "pay the venue"),
            ActionKind::Payment
        );
        assert_eq!(
            raise(ActionKind::Create, None, "a password for the new account"),
            ActionKind::Credential
        );
    }

    #[test]
    fn ordinary_words_stay() {
        assert_eq!(
            raise(
                ActionKind::Post,
                Some("We shipped dark mode"),
                "release post"
            ),
            ActionKind::Post
        );
        assert_eq!(
            raise(ActionKind::Send, None, "weekly update to the team"),
            ActionKind::Send
        );
    }

    #[test]
    fn code_steps_and_the_fixed_core_are_not_raised() {
        assert_eq!(
            raise(
                ActionKind::Merge,
                None,
                "fix the payment form's password field"
            ),
            ActionKind::Merge
        );
        assert_eq!(
            raise(ActionKind::Deploy, Some("api key rotation"), "deploy"),
            ActionKind::Deploy
        );
        assert_eq!(
            raise(ActionKind::AsOwner, Some("pay"), "x"),
            ActionKind::AsOwner
        );
    }

    #[test]
    fn the_fixed_core_is_the_owners_whatever_the_policy() {
        for kind in ActionKind::ALL.iter().filter(|k| k.is_fixed_core()) {
            for policy in [Some(&external()), Some(&Approver::Nobody), None] {
                assert_eq!(
                    effective_approver(&agent(), *kind, policy),
                    Approver::Owner,
                    "{kind}"
                );
            }
        }
    }

    #[test]
    fn a_configurable_kind_follows_its_policy() {
        assert_eq!(
            effective_approver(&agent(), ActionKind::Post, Some(&external())),
            external()
        );
        assert_eq!(
            effective_approver(&agent(), ActionKind::Merge, None),
            Approver::Owner
        );
    }

    #[test]
    fn the_default_agent_is_always_the_owners() {
        assert_eq!(
            effective_approver(&AgentId::MAIN, ActionKind::Post, Some(&Approver::Nobody)),
            Approver::Owner
        );
    }

    #[test]
    fn policies_that_escalate_are_refused() {
        for approver in [external(), Approver::Nobody] {
            let policy = Policy {
                kind: ActionKind::Payment,
                approver: approver.clone(),
            };
            assert_eq!(
                check_policy(&agent(), &policy),
                Err(PolicyError::FixedCore(ActionKind::Payment))
            );
            let main_post = Policy {
                kind: ActionKind::Post,
                approver,
            };
            assert_eq!(
                check_policy(&AgentId::MAIN, &main_post),
                Err(PolicyError::DefaultAgent)
            );
        }
        let owner_payment = Policy {
            kind: ActionKind::Payment,
            approver: Approver::Owner,
        };
        assert_eq!(check_policy(&agent(), &owner_payment), Ok(()));
    }

    #[test]
    fn one_policy_per_kind() {
        let post = |approver| Policy {
            kind: ActionKind::Post,
            approver,
        };
        assert_eq!(
            validate_policies(&agent(), &[post(external()), post(Approver::Nobody)]),
            Err(PolicyError::Duplicate(ActionKind::Post))
        );
        assert_eq!(
            validate_policies(
                &agent(),
                &[
                    post(external()),
                    Policy {
                        kind: ActionKind::Merge,
                        approver: Approver::Nobody
                    }
                ]
            ),
            Ok(())
        );
    }

    #[test]
    fn multi_approver_policies_follow_the_same_fixed_core_rules() {
        let group = Approver::from_externals([
            ApproverId::parse("example-lead").unwrap(),
            ApproverId::parse("example-peer").unwrap(),
        ])
        .unwrap();
        assert_eq!(
            check_policy(
                &agent(),
                &Policy {
                    kind: ActionKind::Deploy,
                    approver: group.clone(),
                }
            ),
            Ok(())
        );
        assert_eq!(
            check_policy(
                &agent(),
                &Policy {
                    kind: ActionKind::Secret,
                    approver: group.clone(),
                }
            ),
            Err(PolicyError::FixedCore(ActionKind::Secret))
        );
        assert_eq!(
            check_policy(
                &AgentId::MAIN,
                &Policy {
                    kind: ActionKind::Deploy,
                    approver: group.clone(),
                }
            ),
            Err(PolicyError::DefaultAgent)
        );
        assert_eq!(
            effective_approver(&agent(), ActionKind::Secret, Some(&group)),
            Approver::Owner
        );
        assert_eq!(
            effective_approver(&agent(), ActionKind::Deploy, Some(&group)),
            group
        );
    }

    #[test]
    fn zero_width_smuggling_raises_and_policy_table_preserves_fixed_core() {
        assert_eq!(
            raise(
                ActionKind::Send,
                Some("Reset your p\u{200B}assword here"),
                "help"
            ),
            ActionKind::Credential
        );
        let table = policy_table(
            &agent(),
            &[
                Policy {
                    kind: ActionKind::Post,
                    approver: external(),
                },
                Policy {
                    kind: ActionKind::Merge,
                    approver: Approver::Nobody,
                },
            ],
        )
        .unwrap();
        let client = PrincipalId::new("client-a").unwrap();
        let main = PrincipalId::new("main").unwrap();
        assert_eq!(
            table.effective_authority(&client, &ActionKind::Merge.to_effect_class()),
            Authority::Autonomous
        );
        assert_eq!(
            table.effective_authority(&main, &ActionKind::Merge.to_effect_class()),
            Authority::Owner
        );
        assert_eq!(
            table.effective_authority(&client, &ActionKind::Payment.to_effect_class()),
            Authority::Owner
        );
        assert_eq!(
            policy_table(
                &agent(),
                &[Policy {
                    kind: ActionKind::Payment,
                    approver: Approver::Nobody,
                }],
            ),
            Err(PolicyError::FixedCore(ActionKind::Payment))
        );
        assert_eq!(
            effective_approver_for_guest(ActionKind::Post, None, None),
            Err("guest_owner_approver_required")
        );
        assert_eq!(
            effective_approver_for_guest(
                ActionKind::Payment,
                Some(&Approver::Owner),
                Some(&Approver::Owner)
            ),
            Err("guest_owner_approver_required")
        );
        let guest_owner = external();
        assert_eq!(
            effective_approver_for_guest(
                ActionKind::Payment,
                Some(&Approver::Owner),
                Some(&guest_owner)
            ),
            Ok(guest_owner.clone())
        );
        assert_eq!(
            effective_approver_for_guest(ActionKind::Post, None, Some(&guest_owner)),
            Ok(guest_owner)
        );
    }
}
