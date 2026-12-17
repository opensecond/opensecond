//! Session continuation and transcript-relinking rules shared across server and runners.
//!
//! When a failover moves a turn from one provider instance to another, these pure helpers decide
//! whether the session can relink its transcript file, resume a shared session store, or must start
//! afresh with room context handover.

use std::fmt;
use std::path::PathBuf;

use super::{DriverKind, ProviderRecord, continuation_family};

/// Preface added to the first turn when a room or session had to start afresh after an unresumable
/// conversation or explicit reset.
pub const STARTED_AFRESH_PREFACE: &str = "(Your earlier conversation in this room could not be resumed, so this is a fresh session. What the room said recently:)";

/// What happened to conversation continuation when a pool switched instances or reset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ContinuationOutcome {
    /// A Claude Code transcript was linked into the target config directory and resumed.
    Relinked,
    /// A driver with shared continuation state (for example Codex shadow homes) resumed directly.
    ResumedShared,
    /// Continuation failed or was disabled, so the session fell back to a fresh session with
    /// context handover.
    StartedAfresh,
    /// Every eligible member in the pool was limited; the session is waiting for a reset.
    Exhausted,
    /// The owner explicitly requested a fresh session via "Start afresh".
    ManualReset,
    /// A task worker crossed an incompatible engine family boundary with a lossless handoff.
    CrossEngineHandoff,
}

impl ContinuationOutcome {
    /// Its wire word (`relinked`, `resumed_shared`, `started_afresh`, `exhausted`,
    /// `manual_reset`, `cross_engine_handoff`).
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Relinked => "relinked",
            Self::ResumedShared => "resumed_shared",
            Self::StartedAfresh => "started_afresh",
            Self::Exhausted => "exhausted",
            Self::ManualReset => "manual_reset",
            Self::CrossEngineHandoff => "cross_engine_handoff",
        }
    }

    /// Parses a wire word into a [`ContinuationOutcome`].
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "relinked" => Some(Self::Relinked),
            "resumed_shared" => Some(Self::ResumedShared),
            "started_afresh" => Some(Self::StartedAfresh),
            "exhausted" => Some(Self::Exhausted),
            "manual_reset" => Some(Self::ManualReset),
            "cross_engine_handoff" => Some(Self::CrossEngineHandoff),
            _ => None,
        }
    }
}

impl fmt::Display for ContinuationOutcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How two provider instances continue an in-flight conversation across a switch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationStrategy {
    /// Relink the Claude JSONL transcript file and sub-agent folder before `--resume`.
    RelinkTranscript,
    /// Resume directly against the shared backing session store (`CODEX_HOME` / `OpenCode` server).
    SharedStore,
    /// Start a fresh session with recent-context handover.
    FreshOnly,
}

/// Picks the continuation strategy when moving from `from` to `to`.
#[must_use]
pub fn strategy_for(
    from: &ProviderRecord,
    to: &ProviderRecord,
    relink_enabled: bool,
    force_afresh: bool,
) -> ContinuationStrategy {
    if force_afresh || !relink_enabled {
        return ContinuationStrategy::FreshOnly;
    }
    if continuation_family(from) != continuation_family(to) {
        return ContinuationStrategy::FreshOnly;
    }
    match to.driver {
        DriverKind::Claude | DriverKind::Http => ContinuationStrategy::RelinkTranscript,
        DriverKind::Codex | DriverKind::OpenCode => ContinuationStrategy::SharedStore,
        DriverKind::Acp | DriverKind::Other(_) => ContinuationStrategy::FreshOnly,
    }
}

/// Claude Code's project folder slug for a working directory (`/` or non-alphanumeric → `-`).
#[must_use]
pub fn claude_project_slug(cwd: &str) -> String {
    cwd.chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect()
}

/// Relative path inside a Claude config folder for `session_id`'s JSONL transcript under `cwd`.
#[must_use]
pub fn claude_transcript_relpath(cwd: &str, session_id: &str) -> PathBuf {
    std::path::Path::new("projects")
        .join(claude_project_slug(cwd))
        .join(format!("{session_id}.jsonl"))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::providers::InstanceId;

    fn id(s: &str) -> InstanceId {
        InstanceId::new(s).unwrap()
    }

    #[test]
    fn outcome_words_round_trip() {
        for outcome in [
            ContinuationOutcome::Relinked,
            ContinuationOutcome::ResumedShared,
            ContinuationOutcome::StartedAfresh,
            ContinuationOutcome::Exhausted,
            ContinuationOutcome::ManualReset,
        ] {
            assert_eq!(ContinuationOutcome::parse(outcome.as_str()), Some(outcome));
        }
        assert_eq!(ContinuationOutcome::parse("unknown"), None);
    }

    #[test]
    fn strategy_matches_family_and_driver() {
        let mut c1 = ProviderRecord::new(id("c1"), DriverKind::Claude, "Claude 1");
        c1.config_dir = Some("~/.claude-1".to_owned());
        let mut c2 = ProviderRecord::new(id("c2"), DriverKind::Claude, "Claude 2");
        c2.config_dir = Some("~/.claude-2".to_owned());
        assert_eq!(
            strategy_for(&c1, &c2, true, false),
            ContinuationStrategy::RelinkTranscript
        );
        assert_eq!(
            strategy_for(&c1, &c2, true, true),
            ContinuationStrategy::FreshOnly
        );
        assert_eq!(
            strategy_for(&c1, &c2, false, false),
            ContinuationStrategy::FreshOnly
        );

        let mut x1 = ProviderRecord::new(id("x1"), DriverKind::Codex, "Codex 1");
        x1.shadow_home = Some("~/.codex-1".to_owned());
        let mut x2 = ProviderRecord::new(id("x2"), DriverKind::Codex, "Codex 2");
        x2.shadow_home = Some("~/.codex-2".to_owned());
        assert_eq!(
            strategy_for(&x1, &x2, true, false),
            ContinuationStrategy::SharedStore
        );
        x2.codex_home = Some("/tmp/other-codex".to_owned());
        assert_eq!(
            strategy_for(&x1, &x2, true, false),
            ContinuationStrategy::FreshOnly
        );
    }

    #[test]
    fn transcript_relpath_uses_cross_platform_join() {
        let rel = claude_transcript_relpath("/w/app", "sess-1");
        assert_eq!(
            rel,
            Path::new("projects").join("-w-app").join("sess-1.jsonl")
        );
    }
}
