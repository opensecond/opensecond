//! Per-driver live reconfiguration and idle compaction strategies.
//!
//! Keeps driver capabilities out of the shared session loop: each [`DriverKind`] declares whether
//! model and permission updates apply in-place on a running agent or require a process restart,
//! and whether automatic idle/on-return `/compact` is supported (along with its default window).

use opensecond_core::providers::{CompactionPolicy, DriverKind};

use super::LiveReconfigure;

/// Default auto-compact window (in tokens) for ACP sessions when no per-instance override is set.
///
/// The runner's idle compaction helpers trigger at half this window (`225_000` tokens), keeping
/// long ACP sessions well below native high-water compaction (~500K tokens).
pub const DEFAULT_ACP_AUTO_COMPACT_WINDOW: u32 = 450_000;

/// How a running agent applies a model or permission change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReconfigureStrategy {
    /// Close and respawn the agent process so new CLI flags or startup settings take effect.
    Restart,
    /// Apply the change directly on the running agent process without respawning.
    InPlace,
}

/// How a driver participates in automatic on-return and proactive idle `/compact`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactStrategy {
    /// Whether this driver accepts `/compact` turns for idle/on-return compaction.
    pub supports_compact: bool,
    /// Default auto-compact window when no explicit per-instance `auto_compact_window` is set.
    pub default_auto_compact_window: Option<u32>,
}

impl CompactStrategy {
    /// Resolves the effective [`CompactionPolicy`] for this driver, returning `None` when
    /// automatic compaction is unsupported.
    #[must_use]
    pub fn resolve_policy(self, configured: Option<&CompactionPolicy>) -> Option<CompactionPolicy> {
        if !self.supports_compact {
            return None;
        }
        let mut policy = configured.cloned().unwrap_or_default();
        if policy.auto_compact_window.is_none() {
            policy.auto_compact_window = self.default_auto_compact_window;
        }
        Some(policy)
    }
}

/// Reconfiguration and compaction capabilities declared per [`DriverKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DriverStrategy {
    /// Strategy for model and reasoning-level updates.
    pub model_reconfigure: ReconfigureStrategy,
    /// Strategy for runtime permission-mode updates.
    pub permission_reconfigure: ReconfigureStrategy,
    /// Automatic idle/on-return compaction capability and default window.
    pub compact: CompactStrategy,
}

impl DriverStrategy {
    /// Returns the strategy for `driver`.
    #[must_use]
    pub const fn for_driver(driver: &DriverKind) -> Self {
        match driver {
            DriverKind::Claude | DriverKind::Http => Self {
                model_reconfigure: ReconfigureStrategy::Restart,
                permission_reconfigure: ReconfigureStrategy::Restart,
                compact: CompactStrategy {
                    supports_compact: true,
                    default_auto_compact_window: None,
                },
            },
            DriverKind::Acp => Self {
                model_reconfigure: ReconfigureStrategy::InPlace,
                permission_reconfigure: ReconfigureStrategy::InPlace,
                compact: CompactStrategy {
                    supports_compact: true,
                    default_auto_compact_window: Some(DEFAULT_ACP_AUTO_COMPACT_WINDOW),
                },
            },
            DriverKind::Codex | DriverKind::OpenCode | DriverKind::Other(_) => Self {
                model_reconfigure: ReconfigureStrategy::Restart,
                permission_reconfigure: ReconfigureStrategy::Restart,
                compact: CompactStrategy {
                    supports_compact: false,
                    default_auto_compact_window: None,
                },
            },
        }
    }

    /// Whether this driver supports automatic idle/on-return `/compact`.
    #[must_use]
    pub const fn supports_compact(self) -> bool {
        self.compact.supports_compact
    }

    /// Selects the reconfigure strategy matching `change`.
    #[must_use]
    pub const fn reconfigure_strategy(self, change: &LiveReconfigure) -> ReconfigureStrategy {
        match change {
            LiveReconfigure::Model { .. } => self.model_reconfigure,
            LiveReconfigure::Permission(_) => self.permission_reconfigure,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use opensecond_core::providers::{IdleCompactionMode, compaction};

    use super::*;
    use crate::engine::PermissionPolicy;

    #[test]
    fn claude_and_http_keep_restart_reconfigure_and_default_compaction() {
        for driver in [DriverKind::Claude, DriverKind::Http] {
            let s = DriverStrategy::for_driver(&driver);
            assert_eq!(s.model_reconfigure, ReconfigureStrategy::Restart);
            assert_eq!(s.permission_reconfigure, ReconfigureStrategy::Restart);
            assert!(s.supports_compact());
            assert_eq!(
                s.reconfigure_strategy(&LiveReconfigure::Model {
                    model: "sonnet".to_owned(),
                    effort: Some("high".to_owned()),
                }),
                ReconfigureStrategy::Restart
            );
            assert_eq!(
                s.reconfigure_strategy(&LiveReconfigure::Permission(PermissionPolicy {
                    mode: Some("dontAsk".to_owned()),
                    ask_runner: false,
                })),
                ReconfigureStrategy::Restart
            );
            let policy = s.compact.resolve_policy(None).unwrap();
            assert_eq!(policy.auto_compact_window, None);
            assert_eq!(
                compaction::auto_compact_threshold(Some(&policy)),
                u64::from(compaction::DEFAULT_AUTO_COMPACT_WINDOW)
            );
        }
    }

    #[test]
    fn acp_uses_in_place_reconfigure_and_default_compact_window() {
        let s = DriverStrategy::for_driver(&DriverKind::Acp);
        assert_eq!(s.model_reconfigure, ReconfigureStrategy::InPlace);
        assert_eq!(s.permission_reconfigure, ReconfigureStrategy::InPlace);
        assert!(s.supports_compact());
        assert_eq!(
            s.reconfigure_strategy(&LiveReconfigure::Model {
                model: "gemini-4-neon".to_owned(),
                effort: Some("medium".to_owned()),
            }),
            ReconfigureStrategy::InPlace
        );
        assert_eq!(
            s.reconfigure_strategy(&LiveReconfigure::Permission(PermissionPolicy {
                mode: Some("ask".to_owned()),
                ask_runner: true,
            })),
            ReconfigureStrategy::InPlace
        );

        let default_policy = s.compact.resolve_policy(None).unwrap();
        assert_eq!(
            default_policy.auto_compact_window,
            Some(DEFAULT_ACP_AUTO_COMPACT_WINDOW)
        );
        assert_eq!(
            compaction::effective_idle_compaction(Some(&default_policy)),
            IdleCompactionMode::BeforeCacheExpires
        );
        assert!(!compaction::should_compact_before_cache_expires(
            Some(&default_policy),
            Duration::from_secs(250),
            200_000,
        ));
        assert!(compaction::should_compact_before_cache_expires(
            Some(&default_policy),
            Duration::from_secs(250),
            225_000,
        ));
        // Default policy avoids synchronous pre-turn stalls at 50% and guards only >= 90%.
        assert!(!compaction::should_compact_on_return(
            Some(&default_policy),
            Duration::from_secs(360),
            225_000,
        ));
        assert!(compaction::should_compact_on_return(
            Some(&default_policy),
            Duration::from_secs(360),
            405_000,
        ));

        let on_return = CompactionPolicy {
            idle_compaction: Some(IdleCompactionMode::OnReturn),
            ..CompactionPolicy::default()
        };
        let resolved_on_return = s.compact.resolve_policy(Some(&on_return)).unwrap();
        assert!(!compaction::should_compact_on_return(
            Some(&resolved_on_return),
            Duration::from_secs(360),
            200_000,
        ));
        assert!(compaction::should_compact_on_return(
            Some(&resolved_on_return),
            Duration::from_secs(360),
            225_000,
        ));

        let custom = CompactionPolicy {
            idle_timeout_minutes: Some(20),
            auto_compact_window: Some(360_000),
            idle_compaction: Some(IdleCompactionMode::BeforeCacheExpires),
        };
        let resolved_custom = s.compact.resolve_policy(Some(&custom)).unwrap();
        assert_eq!(resolved_custom, custom);

        let never = CompactionPolicy {
            idle_compaction: Some(IdleCompactionMode::Never),
            ..CompactionPolicy::default()
        };
        let resolved_never = s.compact.resolve_policy(Some(&never)).unwrap();
        assert_eq!(
            resolved_never.auto_compact_window,
            Some(DEFAULT_ACP_AUTO_COMPACT_WINDOW)
        );
        assert!(!compaction::should_compact_on_return(
            Some(&resolved_never),
            Duration::from_secs(600),
            500_000,
        ));
        assert!(!compaction::should_compact_before_cache_expires(
            Some(&resolved_never),
            Duration::from_secs(600),
            500_000,
        ));
    }

    #[test]
    fn codex_opencode_and_unknown_drivers_restart_and_skip_compact() {
        for driver in [
            DriverKind::Codex,
            DriverKind::OpenCode,
            DriverKind::Other("custom".to_owned()),
        ] {
            let s = DriverStrategy::for_driver(&driver);
            assert_eq!(s.model_reconfigure, ReconfigureStrategy::Restart);
            assert_eq!(s.permission_reconfigure, ReconfigureStrategy::Restart);
            assert!(!s.supports_compact());
            let configured = CompactionPolicy {
                idle_timeout_minutes: Some(30),
                auto_compact_window: Some(200_000),
                idle_compaction: Some(IdleCompactionMode::BeforeCacheExpires),
            };
            assert_eq!(s.compact.resolve_policy(Some(&configured)), None);
        }
    }
}
