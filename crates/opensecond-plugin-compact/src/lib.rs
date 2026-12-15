//! Built-in Compact microkernel plugin: per-turn observation masking and a predicted
//! net-saving trigger wrapping [`opensecond_compact`], scored in shadow mode by default.
//!
//! - **Shadow** (the default): every turn start builds [`opensecond_compact::ContextItem`] entries
//!   from the room transcript and recorded tool outputs, runs Stage A observation masking and
//!   [`opensecond_compact::evaluate_trigger`], and keeps a receipt without altering the session.
//! - **Active** (gated behind the 1-week shadow gate unless forced): when a cold reset is
//!   predicted to yield positive net savings, compiles a zero-drift structured checkpoint via
//!   [`opensecond_compact::compile_checkpoint_with_summarizer`] and requests a fresh session for
//!   the turn.
//! - **Off**: scores nothing and requests no resets.
//!
//! Receipts appear in the Lab's Compact stage (`compact:<room>:<message>`), and before/after
//! metrics are exposed under `/api/plugins/compact/{summary,stats,receipts,config}`.

pub mod lab;
pub mod model;
pub mod receipt;
mod routes;
pub mod service;
pub mod stats;
pub mod store;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, BeforeTurnCompactHook, Capability, HookKind, HookRegistrar, MigrationMeta,
    OpenSecondPlugin, PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration,
    PluginRouter, SessionCompactAction, TurnCompletedEvent, TurnContextInput,
};

use crate::service::CompactService;

/// Canonical plugin identifier (`plugin_compact_*` tables, `/api/plugins/compact/*` routes).
pub const COMPACT_PLUGIN_ID: &str = "compact";

const COMPACT_CAPABILITIES: &[Capability] = &[
    Capability::CompactSessions,
    Capability::ObserveTurns,
    Capability::ReadTurns,
    Capability::RegisterRoutes,
    Capability::PluginStorage,
];

const COMPACT_HOOKS: &[HookKind] = &[HookKind::BeforeTurnCompact, HookKind::AfterTurn];

const COMPACT_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("compact_turns"),
}];

const COMPACT_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"mode":{"type":"string","enum":["off","shadow","active"],"default":"shadow"}}}"#;

/// Static microkernel manifest declared by [`CompactPlugin`].
pub const COMPACT_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(COMPACT_PLUGIN_ID),
    name: Cow::Borrowed("Compact"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Scores context bloat per turn with opensecond-compact's Stage A observation masking and \
         predicted net-saving trigger in shadow mode by default; when active, starts fresh \
         sessions from anti-drift checkpoints.",
    ),
    capabilities: Cow::Borrowed(COMPACT_CAPABILITIES),
    hooks: Cow::Borrowed(COMPACT_HOOKS),
    migrations: Cow::Borrowed(COMPACT_MIGRATIONS),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: Some(Cow::Borrowed(COMPACT_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_compact_turns.sql");

/// Built-in Compact plugin.
#[derive(Clone, Debug, Default)]
pub struct CompactPlugin {
    service: CompactService,
}

impl CompactPlugin {
    /// A Compact plugin in shadow mode until its saved settings say otherwise.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Underlying service handle (for tests and diagnostics).
    #[must_use]
    pub const fn service(&self) -> &CompactService {
        &self.service
    }
}

#[derive(Clone, Debug)]
struct CompactHooks {
    service: CompactService,
}

impl BeforeTurnCompactHook for CompactHooks {
    fn before_turn_compact<'a>(
        &'a self,
        input: &'a TurnContextInput,
    ) -> BoxFuture<'a, Result<SessionCompactAction, PluginError>> {
        Box::pin(async move { self.service.before_turn_compact(input).await })
    }
}

impl AfterTurnHook for CompactHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.after_turn(event).await })
    }
}

impl OpenSecondPlugin for CompactPlugin {
    fn manifest(&self) -> &PluginManifest {
        &COMPACT_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "compact_turns", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(CompactHooks {
            service: self.service.clone(),
        });
        hooks.on_before_turn_compact(Arc::clone(&handler) as Arc<dyn BeforeTurnCompactHook>)?;
        hooks.on_after_turn(handler as Arc<dyn AfterTurnHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }
}

#[cfg(test)]
mod tests {
    use opensecond_plugin_sdk::is_valid_plugin_id;

    use super::*;

    #[test]
    fn manifest_declares_compact_hooks_and_default_shadow_mode() {
        let plugin = CompactPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.has_capability(Capability::CompactSessions));
        assert!(manifest.has_capability(Capability::ObserveTurns));
        assert!(manifest.has_capability(Capability::ReadTurns));
        assert!(manifest.has_hook(HookKind::BeforeTurnCompact));
        assert!(manifest.has_hook(HookKind::AfterTurn));
        assert_eq!(plugin.migrations().len(), 1);
        assert_eq!(plugin.service().settings().mode, model::CompactMode::Shadow);
    }

    #[tokio::test]
    async fn uninitialized_service_reports_degraded_health() {
        let plugin = CompactPlugin::new();
        let health = plugin.health().await;
        assert_eq!(
            health.status,
            opensecond_plugin_sdk::PluginHealthStatus::Degraded
        );
    }
}
