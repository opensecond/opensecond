//! Exemptions: the targets for which a configured agent's step of one kind needs no approval,
//! whatever its policy for that kind says (a merge into a staging branch while merges into
//! `main` wait, an API's writes while other writes wait).
//!
//! An exemption is a kind and a target pattern: `*` stands for any run of characters, letters
//! match in either case, and the pattern must match the whole target. A step is exempt only
//! when the guard rails can tell every target it reaches and each one matches an exemption of
//! its kind; a step whose targets can't be told never is. What a step's targets look like is
//! the guard rails' to say:
//!
//! - a push or a merge into a branch: `owner/repo:branch`;
//! - an HTTP write: `METHOD host/path`, then its body when the command holds all of it, JSON
//!   with its keys sorted (`POST api.example.com/v1/deploy {"app":"a1"}`);
//! - a final click in a page: the page's address without its scheme (`app.example.com/board`).
//!
//! The fixed core is never exempt, and the default agent has none.

use std::collections::HashSet;

use super::kind::ActionKind;
use crate::agents::AgentId;

/// The longest target pattern, in characters.
pub const TARGET_MAX: usize = 200;

/// The most exemptions an agent has.
pub const EXEMPTIONS_MAX: usize = 100;

/// A kind of step that needs no approval for targets matching a pattern.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Exemption {
    /// The kind of action.
    pub kind: ActionKind,
    /// The target pattern (`*` for any run of characters).
    pub target: String,
}

/// Why a list of exemptions can't be written.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ExemptionError {
    /// The default agent's every approval is the owner's.
    #[error("the default agent has no exemptions")]
    DefaultAgent,
    /// A fixed-core kind is the owner's, whatever the target.
    #[error("{0} is the fixed core's: it is never exempt")]
    FixedCore(ActionKind),
    /// A pattern that is empty, too long, only wildcards, or holds a control character.
    #[error(
        "exemptions[{0}].target: 1 to {TARGET_MAX} characters, not only `*`, no control characters"
    )]
    Target(usize),
    /// The same exemption twice.
    #[error("exemptions[{0}] is listed twice")]
    Duplicate(usize),
    /// More than [`EXEMPTIONS_MAX`].
    #[error("at most {EXEMPTIONS_MAX} exemptions")]
    TooMany,
}

/// Checks `agent`'s whole list of exemptions.
///
/// # Errors
///
/// [`ExemptionError`].
pub fn validate_exemptions(
    agent: &AgentId,
    exemptions: &[Exemption],
) -> Result<(), ExemptionError> {
    if exemptions.is_empty() {
        return Ok(());
    }
    if agent.is_main() {
        return Err(ExemptionError::DefaultAgent);
    }
    if exemptions.len() > EXEMPTIONS_MAX {
        return Err(ExemptionError::TooMany);
    }
    let mut seen = HashSet::new();
    for (index, exemption) in exemptions.iter().enumerate() {
        if exemption.kind.is_fixed_core() {
            return Err(ExemptionError::FixedCore(exemption.kind));
        }
        let target = exemption.target.trim();
        if target.is_empty()
            || target.chars().count() > TARGET_MAX
            || target.chars().all(|c| c == '*')
            || target.chars().any(char::is_control)
        {
            return Err(ExemptionError::Target(index));
        }
        if !seen.insert((exemption.kind, target.to_lowercase())) {
            return Err(ExemptionError::Duplicate(index));
        }
    }
    Ok(())
}

/// Whether `pattern` matches the whole of `target` (`*` any run of characters, either case).
///
/// ```
/// use opensecond_core::approvals::exemption::target_matches;
///
/// assert!(target_matches("example/*:staging", "Example/app:staging"));
/// assert!(!target_matches("example/*:staging", "example/app:main"));
/// assert!(target_matches("POST api.example.com/v1/items*", "POST api.example.com/v1/items/12"));
/// ```
#[must_use]
pub fn target_matches(pattern: &str, target: &str) -> bool {
    opensecond_capability::target_matches(pattern, target)
}

/// Whether `agent`'s step of `kind` reaching `targets` is exempt: every target matches one of
/// `exemptions` for that kind. No target (they can't be told), a fixed-core kind or the
/// default agent: never.
#[must_use]
pub fn exempt(
    agent: &AgentId,
    exemptions: &[Exemption],
    kind: ActionKind,
    targets: &[String],
) -> bool {
    !targets.is_empty()
        && !kind.is_fixed_core()
        && !agent.is_main()
        && targets.iter().all(|target| {
            exemptions
                .iter()
                .any(|e| e.kind == kind && target_matches(&e.target, target))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent() -> AgentId {
        AgentId::parse("client-a").unwrap()
    }

    fn merge(target: &str) -> Exemption {
        Exemption {
            kind: ActionKind::Merge,
            target: target.to_owned(),
        }
    }

    #[test]
    fn a_pattern_matches_the_whole_target_in_either_case() {
        assert!(target_matches("example/*:staging", "example/app:staging"));
        assert!(target_matches("EXAMPLE/*:staging", "example/app:Staging"));
        assert!(!target_matches(
            "example/*:staging",
            "example/app:staging-old"
        ));
        assert!(!target_matches("example/*:staging", "other/app:staging"));
        assert!(target_matches("*.example.com/*", "app.example.com/board"));
        assert!(target_matches("a*b*c", "aXXbYYc"));
        assert!(!target_matches("a*b*c", "aXXbYY"));
        assert!(target_matches("abc", "abc"));
        assert!(!target_matches("abc", "abcd"));
    }

    #[test]
    fn a_step_is_exempt_only_when_every_target_matches_its_kind() {
        let list = [merge("example/*:staging")];
        let staging = vec!["example/app:staging".to_owned()];
        let both = vec![
            "example/app:staging".to_owned(),
            "example/app:main".to_owned(),
        ];
        assert!(exempt(&agent(), &list, ActionKind::Merge, &staging));
        assert!(!exempt(&agent(), &list, ActionKind::Merge, &both));
        assert!(!exempt(&agent(), &list, ActionKind::Deploy, &staging));
        assert!(!exempt(&agent(), &list, ActionKind::Merge, &[]));
        assert!(!exempt(&AgentId::MAIN, &list, ActionKind::Merge, &staging));
    }

    #[test]
    fn the_fixed_core_the_default_agent_and_bad_patterns_are_refused() {
        assert_eq!(
            validate_exemptions(&agent(), &[merge("example/*:staging")]),
            Ok(())
        );
        assert_eq!(
            validate_exemptions(&AgentId::MAIN, &[merge("example/*:staging")]),
            Err(ExemptionError::DefaultAgent)
        );
        let payment = Exemption {
            kind: ActionKind::Payment,
            target: "shop.example.com/*".to_owned(),
        };
        assert_eq!(
            validate_exemptions(&agent(), &[payment]),
            Err(ExemptionError::FixedCore(ActionKind::Payment))
        );
        for bad in ["", "  ", "*", "**", "a\u{7}b"] {
            assert_eq!(
                validate_exemptions(&agent(), &[merge(bad)]),
                Err(ExemptionError::Target(0)),
                "{bad:?}"
            );
        }
        assert_eq!(
            validate_exemptions(&agent(), &[merge("a:b"), merge("A:B")]),
            Err(ExemptionError::Duplicate(1))
        );
    }
}
