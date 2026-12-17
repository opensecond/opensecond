//! Built-in Wake microkernel plugin: a Value of Computation gate on event wakes, from the
//! zero-I/O [`opensecond_wake`] library.
//!
//! The server's wake rule decides *when* a room's waiting events are due; before the room
//! wakes, the kernel asks this plugin's `wake_gate` hook whether the batch is worth a model
//! turn ([`gate`]). The verdict is **wake**, **ask** (wake, framed to ask the owner one short
//! question), **defer** (coalescing, or past quiet hours) or **drop** (below the floor).
//!
//! - **Active** (the default): verdicts are applied; deferred and dropped batches wait for
//!   the room's next wake (six hours at most), and the kinds someone waits on always wake.
//! - **Shadow**: every verdict is kept as a receipt and the room wakes as before, so each
//!   receipt meets the real outcome of its turn (a reply, a quiet turn that used tools, or
//!   `NO_REPLY`), which calibrates the gate per room and event kind.
//! - **Off**: the room wakes as before and nothing is kept.
//!
//! The kernel fails open: a gate that errs, panics or answers late wakes the room. Receipts
//! appear in the Lab's Wake stage (`wake:<id>`); `/api/plugins/wake/fit` fits the cost
//! constants to the window's outcomes ([`report`]).

pub mod classify;
pub mod dto;
pub mod gate;
pub mod lab;
pub mod replay;
pub mod report;
mod routes;
mod service;
pub mod store;

use std::any::Any;
use std::borrow::Cow;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    AfterTurnHook, Capability, HookKind, HookRegistrar, MigrationMeta, OpenSecondPlugin,
    PluginContext, PluginError, PluginHealth, PluginManifest, PluginMigration, PluginRouter,
    TurnCompletedEvent, WakeGateAction, WakeGateHook, WakeGateInput, WakePostedEvent,
};

use crate::service::WakeGateService;

/// Canonical plugin identifier (`plugin_wake_*` tables, `/api/plugins/wake/*` routes).
pub const WAKE_PLUGIN_ID: &str = "wake";

const WAKE_CAPABILITIES: &[Capability] = &[
    Capability::GateWakes,
    Capability::ObserveTurns,
    Capability::RegisterRoutes,
    Capability::PluginStorage,
];

const WAKE_HOOKS: &[HookKind] = &[HookKind::WakeGate, HookKind::AfterTurn];

const WAKE_MIGRATIONS: &[MigrationMeta] = &[MigrationMeta {
    version: 1,
    name: Cow::Borrowed("wake_tables"),
}];

const WAKE_SETTINGS_SCHEMA: &str = r#"{"type":"object","properties":{"mode":{"type":"string","enum":["off","shadow","active"],"default":"active"}}}"#;

/// Static microkernel manifest declared by [`WakePlugin`].
pub const WAKE_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(WAKE_PLUGIN_ID),
    name: Cow::Borrowed("Wake"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Gates event wakes with opensecond-wake's Value of Computation rule: active by default \
         to hold back what is not worth a turn (or ask/wake when valuable), with shadow and off \
         modes selectable via settings.",
    ),
    capabilities: Cow::Borrowed(WAKE_CAPABILITIES),
    hooks: Cow::Borrowed(WAKE_HOOKS),
    migrations: Cow::Borrowed(WAKE_MIGRATIONS),
    ui_slots: Cow::Borrowed(&[]),
    settings_schema: Some(Cow::Borrowed(WAKE_SETTINGS_SCHEMA)),
    default_enabled: true,
};

const MIGRATION_0001: &str = include_str!("../migrations/0001_wake_tables.sql");

/// Built-in Wake plugin.
#[derive(Clone, Debug)]
pub struct WakePlugin {
    service: WakeGateService,
}

impl Default for WakePlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl WakePlugin {
    /// A Wake plugin in active mode until its saved settings say otherwise.
    #[must_use]
    pub fn new() -> Self {
        Self {
            service: WakeGateService::new(),
        }
    }
}

#[derive(Clone, Debug)]
struct WakeHooks {
    service: WakeGateService,
}

impl WakeGateHook for WakeHooks {
    fn wake_gate<'a>(
        &'a self,
        input: &'a WakeGateInput,
    ) -> BoxFuture<'a, Result<WakeGateAction, PluginError>> {
        Box::pin(async move { Ok(self.service.wake_gate(input)) })
    }

    fn wake_posted<'a>(
        &'a self,
        event: &'a WakePostedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.service.wake_posted(event);
            Ok(())
        })
    }
}

impl AfterTurnHook for WakeHooks {
    fn after_turn<'a>(
        &'a self,
        event: &'a TurnCompletedEvent,
    ) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move {
            self.service.after_turn(event);
            Ok(())
        })
    }
}

impl OpenSecondPlugin for WakePlugin {
    fn manifest(&self) -> &PluginManifest {
        &WAKE_MANIFEST
    }

    fn migrations(&self) -> Vec<PluginMigration> {
        vec![PluginMigration::named(1, "wake_tables", MIGRATION_0001)]
    }

    fn init<'a>(&'a self, ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        Box::pin(async move { self.service.init(ctx).await })
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.service.clone()))
    }

    fn register_hooks(&self, hooks: &mut HookRegistrar<'_>) -> Result<(), PluginError> {
        let handler = Arc::new(WakeHooks {
            service: self.service.clone(),
        });
        hooks.on_wake_gate(Arc::clone(&handler) as Arc<dyn WakeGateHook>)?;
        hooks.on_after_turn(handler as Arc<dyn AfterTurnHook>)?;
        Ok(())
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        Box::pin(async move { self.service.health() })
    }

    fn shutdown(&self) -> BoxFuture<'_, Result<(), PluginError>> {
        Box::pin(async move {
            self.service.flush().await;
            Ok(())
        })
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
    fn manifest_declares_the_gate_and_its_capability() {
        let plugin = WakePlugin::new();
        let manifest = plugin.manifest();
        assert!(is_valid_plugin_id(&manifest.id));
        assert!(manifest.has_capability(Capability::GateWakes));
        assert!(manifest.has_hook(HookKind::WakeGate));
        assert_eq!(plugin.migrations().len(), 1);
    }
}
