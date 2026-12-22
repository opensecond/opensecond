//! The Lab's view of Beliefs (developer mode): counts over the kept belief state, read
//! without touching the live one.

use crate::beliefs::{Beliefs, Snapshot};

/// What the kept belief state holds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BeliefStateStats {
    /// Things (tasks, pull requests, releases, builds) linked to one entity.
    pub linked_entities: u64,
    /// Asks still watched.
    pub open_asks: u64,
    /// Asks no longer watched (settled, answered or closed).
    pub settled_asks: u64,
    /// Claims believed now.
    pub active_claims: u64,
    /// Claims recorded but never believed (the assistant's own).
    pub held_claims: u64,
    /// Claims a newer one replaced (slot revisions).
    pub superseded_claims: u64,
    /// Claims withdrawn (invalidations).
    pub retracted_claims: u64,
    /// Claims in an unresolved conflict.
    pub contested_claims: u64,
}

/// The counts over a kept belief state (`plugin_beliefs_state.state_json`), if this version
/// can read it.
#[must_use]
pub fn state_stats(state_json: &str) -> Option<BeliefStateStats> {
    let snapshot: Snapshot = serde_json::from_str(state_json).ok()?;
    let tallies = Beliefs::from_snapshot(snapshot).tallies().ok()?;
    let n = |v: usize| u64::try_from(v).unwrap_or(u64::MAX);
    Some(BeliefStateStats {
        linked_entities: n(tallies.linked_entities),
        open_asks: n(tallies.open_asks),
        settled_asks: n(tallies.settled_asks),
        active_claims: n(tallies.active_claims),
        held_claims: n(tallies.held_claims),
        superseded_claims: n(tallies.superseded_claims),
        retracted_claims: n(tallies.retracted_claims),
        contested_claims: n(tallies.contested_claims + tallies.other_claims),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_state_has_nothing_and_junk_is_unreadable() {
        let empty = serde_json::to_string(&Beliefs::default().snapshot()).unwrap();
        assert_eq!(state_stats(&empty), Some(BeliefStateStats::default()));
        assert_eq!(state_stats("nope"), None);
    }
}
