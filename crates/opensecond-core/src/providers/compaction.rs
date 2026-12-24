//! Idle timeout and auto-compaction policy for Claude Code provider instances.
//!
//! Pure bounds and decision helpers; the runner enforces these when closing idle processes or
//! triggering proactive compaction turns.

use std::time::Duration;

/// Default minutes a session process stays open while idle.
pub const DEFAULT_IDLE_TIMEOUT_MINUTES: u32 = 10;
/// Shortest configurable idle timeout in minutes.
pub const MIN_IDLE_TIMEOUT_MINUTES: u32 = 1;
/// Longest configurable idle timeout in minutes.
pub const MAX_IDLE_TIMEOUT_MINUTES: u32 = 240;

/// Minimum token threshold for `autoCompactWindow`.
pub const MIN_AUTO_COMPACT_WINDOW: u32 = 100_000;
/// Maximum token threshold for `autoCompactWindow`.
pub const MAX_AUTO_COMPACT_WINDOW: u32 = 1_000_000;
/// Default token threshold used when evaluating idle compaction if no custom window is set.
pub const DEFAULT_AUTO_COMPACT_WINDOW: u32 = 300_000;

/// Prompt cache expiry threshold (4 minutes into the 5-minute TTL) for proactive compaction.
pub const CACHE_EXPIRY_COMPACT_THRESHOLD: Duration = Duration::from_secs(240);
/// Idle duration threshold after which `on-return` compacts an open session with large context.
pub const ON_RETURN_IDLE_THRESHOLD: Duration = Duration::from_secs(300);
/// Percentage of the configured auto-compact window at which a pre-turn emergency hard-ceiling
/// compaction fires even under proactive idle compaction mode.
pub const EMERGENCY_COMPACT_PERCENT: u64 = 90;

/// When an idle Claude session's context should be compacted automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum IdleCompactionMode {
    /// Follow the runner's default behavior (equivalent to [`Self::BeforeCacheExpires`]).
    #[default]
    Default,
    /// Compact when a new turn arrives after the session sat idle past the cache window.
    OnReturn,
    /// Compact in the background shortly before the prompt cache expires while idle.
    BeforeCacheExpires,
    /// Never run automatic idle compaction.
    Never,
}

impl IdleCompactionMode {
    /// Parses a wire string into a mode.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "default" => Some(Self::Default),
            "on-return" => Some(Self::OnReturn),
            "before-cache-expires" => Some(Self::BeforeCacheExpires),
            "never" => Some(Self::Never),
            _ => None,
        }
    }

    /// Its wire string.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::OnReturn => "on-return",
            Self::BeforeCacheExpires => "before-cache-expires",
            Self::Never => "never",
        }
    }
}

/// Per-instance idle process timeout and compaction thresholds.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct CompactionPolicy {
    /// Minutes an open session process waits with no active turn before closing.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub idle_timeout_minutes: Option<u32>,
    /// Context window threshold (100,000–1,000,000 tokens) passed to Claude Code auto-compaction.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub auto_compact_window: Option<u32>,
    /// Idle compaction timing policy.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub idle_compaction: Option<IdleCompactionMode>,
}

impl CompactionPolicy {
    /// Whether every field is unset.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.idle_timeout_minutes.is_none()
            && self.auto_compact_window.is_none()
            && matches!(
                self.idle_compaction,
                None | Some(IdleCompactionMode::Default)
            )
    }
}

/// Effective idle timeout for closing an inactive agent process.
#[must_use]
pub fn effective_idle_timeout(policy: Option<&CompactionPolicy>) -> Duration {
    let mins = policy
        .and_then(|p| p.idle_timeout_minutes)
        .unwrap_or(DEFAULT_IDLE_TIMEOUT_MINUTES)
        .clamp(MIN_IDLE_TIMEOUT_MINUTES, MAX_IDLE_TIMEOUT_MINUTES);
    Duration::from_mins(u64::from(mins))
}

/// Effective idle compaction mode (`Default` resolves to `BeforeCacheExpires`).
#[must_use]
pub fn effective_idle_compaction(policy: Option<&CompactionPolicy>) -> IdleCompactionMode {
    match policy.and_then(|p| p.idle_compaction) {
        None | Some(IdleCompactionMode::Default) => IdleCompactionMode::BeforeCacheExpires,
        Some(other) => other,
    }
}

/// Configured auto-compact window or the baseline default.
#[must_use]
pub fn auto_compact_threshold(policy: Option<&CompactionPolicy>) -> u64 {
    let window = policy
        .and_then(|p| p.auto_compact_window)
        .unwrap_or(DEFAULT_AUTO_COMPACT_WINDOW)
        .clamp(MIN_AUTO_COMPACT_WINDOW, MAX_AUTO_COMPACT_WINDOW);
    u64::from(window)
}

/// Hard-ceiling token count past which an incoming turn triggers an emergency pre-turn compact.
#[must_use]
pub fn emergency_compact_threshold(policy: Option<&CompactionPolicy>) -> u64 {
    auto_compact_threshold(policy) * EMERGENCY_COMPACT_PERCENT / 100
}

/// Whether an idle session should proactively compact before prompt cache expiration.
#[must_use]
pub fn should_compact_before_cache_expires(
    policy: Option<&CompactionPolicy>,
    idle_elapsed: Duration,
    context_tokens: u64,
) -> bool {
    effective_idle_compaction(policy) == IdleCompactionMode::BeforeCacheExpires
        && idle_elapsed >= CACHE_EXPIRY_COMPACT_THRESHOLD
        && context_tokens >= auto_compact_threshold(policy) / 2
}

/// Whether an incoming turn should trigger the emergency hard-ceiling guard (under
/// `BeforeCacheExpires` / `Default`) rather than an explicit `OnReturn` policy.
#[must_use]
pub fn is_emergency_pre_turn_compact(
    policy: Option<&CompactionPolicy>,
    context_tokens: u64,
) -> bool {
    effective_idle_compaction(policy) == IdleCompactionMode::BeforeCacheExpires
        && context_tokens >= emergency_compact_threshold(policy)
}

/// Whether a returning turn should prepend a compaction step.
///
/// Explicit [`IdleCompactionMode::OnReturn`] compacts after [`ON_RETURN_IDLE_THRESHOLD`] once
/// context reaches half the auto-compact window. [`IdleCompactionMode::BeforeCacheExpires`]
/// (including [`IdleCompactionMode::Default`]) only compacts synchronously before a turn as an
/// emergency hard-ceiling guard near context overflow.
#[must_use]
pub fn should_compact_on_return(
    policy: Option<&CompactionPolicy>,
    idle_elapsed: Duration,
    context_tokens: u64,
) -> bool {
    match effective_idle_compaction(policy) {
        IdleCompactionMode::Never => false,
        IdleCompactionMode::OnReturn => {
            idle_elapsed >= ON_RETURN_IDLE_THRESHOLD
                && context_tokens >= auto_compact_threshold(policy) / 2
        }
        IdleCompactionMode::Default | IdleCompactionMode::BeforeCacheExpires => {
            context_tokens >= emergency_compact_threshold(policy)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_bounds_apply() {
        assert_eq!(effective_idle_timeout(None), Duration::from_mins(10));
        assert_eq!(
            effective_idle_compaction(None),
            IdleCompactionMode::BeforeCacheExpires
        );
        let p = CompactionPolicy {
            idle_timeout_minutes: Some(45),
            auto_compact_window: Some(400_000),
            idle_compaction: Some(IdleCompactionMode::BeforeCacheExpires),
        };
        assert_eq!(effective_idle_timeout(Some(&p)), Duration::from_mins(45));
        assert!(should_compact_before_cache_expires(
            Some(&p),
            Duration::from_secs(250),
            210_000
        ));
        assert!(!should_compact_before_cache_expires(
            Some(&p),
            Duration::from_secs(100),
            210_000
        ));
        assert!(!should_compact_on_return(
            Some(&p),
            Duration::from_secs(400),
            210_000
        ));
        assert!(!is_emergency_pre_turn_compact(Some(&p), 210_000));
        assert!(should_compact_on_return(
            Some(&p),
            Duration::from_secs(0),
            360_000
        ));
        assert!(is_emergency_pre_turn_compact(Some(&p), 360_000));
    }

    #[test]
    fn default_prefers_proactive_idle_and_guards_only_hard_ceiling() {
        assert!(should_compact_before_cache_expires(
            None,
            Duration::from_secs(240),
            150_000
        ));
        assert!(!should_compact_on_return(
            None,
            Duration::from_mins(12),
            200_000
        ));
        assert!(!should_compact_on_return(
            None,
            Duration::from_mins(12),
            269_999
        ));
        assert!(should_compact_on_return(
            None,
            Duration::from_secs(30),
            270_000
        ));
        assert!(is_emergency_pre_turn_compact(None, 270_000));

        let acp_default = CompactionPolicy {
            auto_compact_window: Some(450_000),
            ..CompactionPolicy::default()
        };
        assert!(!should_compact_on_return(
            Some(&acp_default),
            Duration::from_mins(12),
            268_000
        ));
        assert!(should_compact_on_return(
            Some(&acp_default),
            Duration::from_secs(10),
            405_000
        ));
    }

    #[test]
    fn explicit_on_return_preserves_half_window_after_idle() {
        let p = CompactionPolicy {
            idle_compaction: Some(IdleCompactionMode::OnReturn),
            ..CompactionPolicy::default()
        };
        assert!(!should_compact_on_return(
            Some(&p),
            Duration::from_secs(299),
            200_000
        ));
        assert!(should_compact_on_return(
            Some(&p),
            Duration::from_secs(300),
            150_000
        ));
        assert!(!is_emergency_pre_turn_compact(Some(&p), 290_000));
        assert!(!should_compact_before_cache_expires(
            Some(&p),
            Duration::from_secs(600),
            250_000
        ));
    }

    #[test]
    fn never_disables_all_automatic_idle_compaction() {
        let p = CompactionPolicy {
            idle_compaction: Some(IdleCompactionMode::Never),
            ..CompactionPolicy::default()
        };
        assert!(!should_compact_on_return(
            Some(&p),
            Duration::from_secs(600),
            500_000
        ));
        assert!(!should_compact_before_cache_expires(
            Some(&p),
            Duration::from_secs(600),
            500_000
        ));
        assert!(!is_emergency_pre_turn_compact(Some(&p), 500_000));
    }
}
