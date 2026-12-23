//! Built-in Developer Mode Lab microkernel plugin (`opensecond-plugin-lab`).
//!
//! Owns the Lab's read-only gate receipt inspection, owner verdict labels, scoreboard against an
//! equal-budget random baseline, offline threshold replay, and `/api/lab/*` HTTP routes.

pub mod host;
pub mod math;
mod receipts;
mod replay;
mod routes;
mod score;
pub mod service;

use std::any::Any;
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use futures_util::future::BoxFuture;
use opensecond_plugin_sdk::{
    Capability, HookKind, OpenSecondPlugin, PluginContext, PluginError, PluginHealth,
    PluginManifest, PluginRouter, PluginSlotKind, UiSlotDecl,
};

pub use crate::host::{
    BeliefStateStats, BeliefsReceiptRow, CompactTurnRow, FocusEventRow, LabStorage,
    LabStorageError, MAX_LAB_LABELS, NoLabStorage, PerceiveDecisionRow, StoredLabLabel, WakeCounts,
    WakeReceiptRow,
};
pub use crate::service::{LabError, LabService};

/// Canonical plugin identifier for Developer Mode Lab.
pub const LAB_PLUGIN_ID: &str = "lab";

const LAB_CAPABILITIES: &[Capability] = &[Capability::RegisterRoutes];

const LAB_HOOKS: &[HookKind] = &[];

const LAB_UI_SLOTS: &[UiSlotDecl] = &[UiSlotDecl {
    slot: PluginSlotKind::SettingsPanel,
    slot_id: Cow::Borrowed("lab-inspector"),
    title: Cow::Borrowed("Lab"),
    description: Some(Cow::Borrowed(
        "Gate receipts, labels, scoreboard, and offline threshold replay.",
    )),
    route: Some(Cow::Borrowed("/api/lab/trace")),
    priority: 80,
}];

/// Static microkernel manifest declared by [`LabPlugin`].
pub const LAB_MANIFEST: PluginManifest = PluginManifest {
    id: Cow::Borrowed(LAB_PLUGIN_ID),
    name: Cow::Borrowed("Lab"),
    version: Cow::Borrowed(env!("CARGO_PKG_VERSION")),
    description: Cow::Borrowed(
        "Developer mode's Lab: gate receipts, owner labels, scoreboard, and offline replay.",
    ),
    capabilities: Cow::Borrowed(LAB_CAPABILITIES),
    hooks: Cow::Borrowed(LAB_HOOKS),
    migrations: Cow::Borrowed(&[]),
    ui_slots: Cow::Borrowed(LAB_UI_SLOTS),
    settings_schema: None,
    default_enabled: true,
};

#[derive(Debug, Default)]
struct LabPluginInner {
    initialized: AtomicBool,
    service: OnceLock<LabService>,
}

/// Shared handle passed into Lab HTTP handlers; supports binding before or after `init`.
#[derive(Clone, Debug, Default)]
pub(crate) struct LabPluginState {
    inner: Arc<LabPluginInner>,
}

impl LabPluginState {
    fn bind_service(&self, service: LabService) {
        drop(self.inner.service.set(service));
    }

    pub(crate) fn service(&self) -> Option<&LabService> {
        self.inner.service.get()
    }

    fn mark_initialized(&self) {
        self.inner.initialized.store(true, Ordering::Release);
    }

    fn is_initialized(&self) -> bool {
        self.inner.initialized.load(Ordering::Acquire)
    }

    fn is_bound(&self) -> bool {
        self.inner.service.get().is_some()
    }
}

/// Built-in OpenSecond microkernel plugin owning `/api/lab/*`.
#[derive(Clone, Debug, Default)]
pub struct LabPlugin {
    state: LabPluginState,
}

impl LabPlugin {
    /// Creates an unbound [`LabPlugin`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Binds the kernel-backed [`LabService`] adapter used by `/api/lab/*`.
    pub fn bind_service(&self, service: LabService) {
        self.state.bind_service(service);
    }

    /// Returns the bound [`LabService`], if available.
    #[must_use]
    pub fn service(&self) -> Option<&LabService> {
        self.state.service()
    }
}

impl OpenSecondPlugin for LabPlugin {
    fn manifest(&self) -> &PluginManifest {
        &LAB_MANIFEST
    }

    fn as_any(&self) -> Option<&dyn Any> {
        Some(self)
    }

    fn init<'a>(&'a self, _ctx: &'a PluginContext) -> BoxFuture<'a, Result<(), PluginError>> {
        self.state.mark_initialized();
        Box::pin(async { Ok(()) })
    }

    fn route_prefix(&self) -> Option<&'static str> {
        Some("/api/lab")
    }

    fn register_routes(&self, router: PluginRouter) -> PluginRouter {
        router.merge(routes::router(self.state.clone()))
    }

    fn health(&self) -> BoxFuture<'_, PluginHealth> {
        let ready = self.state.is_initialized() && self.state.is_bound();
        Box::pin(async move {
            if ready {
                PluginHealth::healthy()
            } else {
                PluginHealth::degraded("Lab plugin waiting for initialization and service binding.")
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use opensecond_core::ManualClock;
    use opensecond_plugin_sdk::{PluginHealthStatus, is_valid_plugin_id};
    use tower::ServiceExt as _;

    use super::*;

    #[test]
    fn manifest_and_openapi_routes_match_contract() {
        let plugin = LabPlugin::new();
        assert!(is_valid_plugin_id(&plugin.manifest().id));
        assert_eq!(plugin.manifest().id, LAB_PLUGIN_ID);
        assert_eq!(plugin.route_prefix(), Some("/api/lab"));
        assert!(plugin.manifest().default_enabled);

        let router = plugin.register_routes(PluginRouter::new());
        let doc = router.into_inner().into_openapi();
        assert_eq!(doc.paths.paths.len(), 4);
        for path in [
            "/api/lab/trace",
            "/api/lab/labels",
            "/api/lab/scoreboard",
            "/api/lab/replay",
        ] {
            assert!(
                doc.paths.paths.contains_key(path),
                "missing lab route {path}"
            );
        }
    }

    #[tokio::test]
    async fn init_bind_health_and_routes_work() {
        let plugin = LabPlugin::new();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Degraded);

        let now = "2026-12-10T12:00:00Z".parse().unwrap();
        let service = LabService::new(
            Arc::new(NoLabStorage),
            Arc::new(ManualClock::new(now)),
            "quiet",
        );
        plugin.bind_service(service);
        let ctx = PluginContext::builder(LAB_MANIFEST.clone())
            .with_clock(Arc::new(ManualClock::new(now)))
            .build();
        plugin.init(&ctx).await.unwrap();
        assert_eq!(plugin.health().await.status, PluginHealthStatus::Healthy);

        let app = plugin
            .register_routes(PluginRouter::new())
            .into_inner()
            .split_for_parts()
            .0;

        let resp = app
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/lab/trace")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);

        let bad_label = app
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/lab/labels")
                    .body(Body::from(r#"{"receiptId":"bad:1","verdict":"right"}"#))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(bad_label.status(), StatusCode::BAD_REQUEST);
    }
}
