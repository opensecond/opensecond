//! External memory sharing rules for `/mcp/external` (no I/O): default-OFF master switch,
//! explicit per-Space opt-in, and sensitive-fact exclusion.

use crate::SpaceId;
use crate::memory::facts::{CATEGORIES, Fact};

/// Non-sensitive owner fact categories open to external `/mcp/external` memory reads and writes.
pub const EXTERNAL_WRITABLE_CATEGORIES: [&str; 5] =
    ["people", "work", "preferences", "home", "projects"];

/// Persisted server-wide configuration controlling external memory sharing over `/mcp/external`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExternalMemorySettings {
    /// Master kill-switch; strictly `false` by default.
    pub external_memory_enabled: bool,
    /// Spaces explicitly opted in for external memory sharing; strictly empty by default.
    pub allowed_spaces: Vec<SpaceId>,
}

impl ExternalMemorySettings {
    /// Returns `true` only when the master switch is ON and `space` is explicitly opted in.
    #[must_use]
    pub fn allows_space(&self, space: SpaceId) -> bool {
        self.external_memory_enabled && self.allowed_spaces.contains(&space)
    }

    /// Deduplicates `allowed_spaces` preserving first-seen order and drops non-positive ids.
    #[must_use]
    pub fn normalized(mut self) -> Self {
        let mut seen = Vec::with_capacity(self.allowed_spaces.len());
        for space in self.allowed_spaces.drain(..) {
            if space.get() > 0 && !seen.contains(&space) {
                seen.push(space);
            }
        }
        self.allowed_spaces = seen;
        self
    }
}

/// Returns `true` when `fact` may be read over `/mcp/external`: it belongs to a standard owner
/// category and is never sensitive (`sensitive` flag or `health` / `money` category).
#[must_use]
pub fn is_external_readable_fact(fact: &Fact) -> bool {
    CATEGORIES.contains(&fact.category.as_str()) && !fact.is_sensitive()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fact(category: &str, sensitive: Option<&str>) -> Fact {
        Fact {
            id: format!("{category}/sample"),
            category: category.to_owned(),
            title: "Sample".to_owned(),
            text: "Details.".to_owned(),
            sensitive: sensitive.map(str::to_owned),
            ..Fact::default()
        }
    }

    #[test]
    fn defaults_are_strictly_off_with_no_allowed_spaces() {
        let settings = ExternalMemorySettings::default();
        assert!(!settings.external_memory_enabled);
        assert_eq!(settings.allowed_spaces, []);
        assert!(!settings.allows_space(SpaceId::PERSONAL));
        assert!(!settings.allows_space(SpaceId::new(2)));
    }

    #[test]
    fn allows_space_requires_master_switch_and_opt_in() {
        let off_with_space = ExternalMemorySettings {
            external_memory_enabled: false,
            allowed_spaces: vec![SpaceId::PERSONAL],
        };
        assert!(!off_with_space.allows_space(SpaceId::PERSONAL));

        let on_with_space = ExternalMemorySettings {
            external_memory_enabled: true,
            allowed_spaces: vec![SpaceId::new(2), SpaceId::new(2), SpaceId::new(0)],
        }
        .normalized();
        assert_eq!(on_with_space.allowed_spaces, vec![SpaceId::new(2)]);
        assert!(!on_with_space.allows_space(SpaceId::PERSONAL));
        assert!(on_with_space.allows_space(SpaceId::new(2)));
    }

    #[test]
    fn excludes_sensitive_health_money_and_non_owner_categories() {
        for cat in EXTERNAL_WRITABLE_CATEGORIES {
            assert!(is_external_readable_fact(&fact(cat, None)), "{cat}");
            assert!(!is_external_readable_fact(&fact(cat, Some("yes"))), "{cat}");
        }
        assert!(!is_external_readable_fact(&fact("health", None)));
        assert!(!is_external_readable_fact(&fact("money", None)));
        assert!(!is_external_readable_fact(&fact("agent-helper", None)));
    }
}
