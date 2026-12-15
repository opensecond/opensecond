//! Built-in Beliefs microkernel plugin: keeps what the hut knows true, so a Needs you ask that
//! the world has already settled comes down on its own, with a receipt.
//!
//! Three Bunyan stages, all zero-I/O:
//!
//! 1. **Perceive** (wired in by the host as a [`GroundingSource`]) reads each chat turn's
//!    mentions and claims.
//! 2. **Ground** ([`opensecond_ground`]) links every thing an ask, a task change or a program's
//!    event names (a task, a pull request, a release, a build) to one entity through its
//!    external key (the Stage 0 fast path, no model), and grounds chat claims the full way.
//! 3. **Revise** ([`opensecond_revision`]) believes the facts, entrenched by who said them (the
//!    assistant's own claims are held, never believed), and keeps each waiting ask as a
//!    dependent with one support set per thing it waits on. When the last one falls to a
//!    structured fact (the task closed, the pull request merged, a newer release out, the
//!    build uploaded), the truth-maintenance cascade settles the ask and the plugin withdraws
//!    it, its history saying what settled it.

mod beliefs;
pub mod dto;
pub mod lab;
mod refs;
mod routes;
mod service;
mod signals;
mod store;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, Capability, GroundingSource, HookKind, HookRegistrar, MigrationMeta,
    OnSignalEventHook, OnTaskEventHook, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginMigration, PluginRouter, SignalEvent, TaskLifecycleEvent,
    TurnCompletedEvent,
};

use crate::service::BeliefsService;

/// Canonical plugin identifier (`plugin_beliefs_*` tables, `/api/plugins/beliefs/*` routes).
pub const BELIEFS_PLUGIN_ID: &str = "beliefs";

const BELIEFS_CAPABILITIES: &[Capability] = &[
    Capability::ReadTasks,
    Capability::ReadSignals,
    Capability::ObserveTurns,
    Capability::RegisterRoutes,
    Capability::PluginStorage,
    Capability::ResolveAsks,
];

const BELIEFS_HOOKS: &[HookKind] = &[
    HookKind::OnTaskEvent,
    HookKind::OnSignalEvent,
    HookKind::AfterTurn,
];

const BELIEFS_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("beliefs_tables"),
}];

const BELIEFS_SETTINGS_SCHEMA: &str =
    r#"{"type":"object","properties":{"closeStaleAsks":{"type":"boolean","default":true}}}"#;

/// Static microkernel manifest declared by [`BeliefsPlugin`].
pub const BELIEFS_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(BELIEFS_PLUGIN_ID),
    name: Cow::Borrowed("Beliefs"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Grounds what tasks, programs and chat say with opensecond-ground and keeps it true with \
         opensecond-revision, taking down asks the world already settled.",
    ),
    capabilities: Cow::Borrowed(BELIEFS_CAPABILITIES),
    hooks: Cow::Borrowed(BELIEFS_HOOKS),
    migrations: Cow::Borrowed(BELIEFS_MIGRATIONS),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: Some(Cow::Borrowed(BELIEFS_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_beliefs_tables.sql");

/// Built-in Beliefs plugin.
#[derive(Clone, Debug)]
pub struct BeliefsPlugin {
    service: BeliefsService,
}

impl Default for BeliefsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl BeliefsPlugin {
    /// A Beliefs plugin with no chat perceiver: it grounds tasks and programs' events only.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: BeliefsService::new(None),
        }
    }

    /// A Beliefs plugin that also grounds what `grounding` perceives in each chat turn.
    #[must_use]
    pub fn with_grounding(grounding: Arc<dyn GroundingSource>) -> Self {
        Self {
            service: BeliefsService::new(Some(grounding)),
        }
    }
}

#[derive(Clone, Debug)]
struct BeliefsHooks {
    service: BeliefsService,
}

impl OnTaskEventHook for BeliefsHooks {
    fn on_task_event<'a>(
        &'a self,
        event: &'a TaskLifecycleEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_task_event(event).await })
    }
}

impl OnSignalEventHook for BeliefsHooks {
    fn on_signal_event<'a>(
        &'a self,
        event: &'a SignalEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.on_signal_event(event).await })
    }
}

impl AfterTurnHook for BeliefsHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.after_turn(event).await })
    }
}

impl OpenSecondPlugin for BeliefsPlugin {
    fn manifest(&self) -> &PluginManifest {
        &BELIEFS_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "beliefs_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(BeliefsHooks {
            service: self.service.clone(),
        });
        hooks.on_task_event(Arc::clone(&handler) as Arc<dyn OnTaskEventHook>)?;
        hooks.on_signal_event(Arc::clone(&handler) as Arc<dyn OnSignalEventHook>)?;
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
    fn manifest_declares_its_capabilities_and_hooks() {
        let plugin = BeliefsPlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.has_capability(Capability::ResolveAsks));
        assert_eq!(manifest.hooks.len(), 3);
        assert_eq!(plugin.migrations().len(), 1);
    }
}
