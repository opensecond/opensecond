//! WhatsApp and Gmail OAuth callback HTTP routes exposed by the Messaging plugin.

use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::MessagingPluginState;

mod gmail;
mod whatsapp;

/// Builds the full-path `OpenApiRouter` for all 5 Messaging plugin operations across 4 paths.
pub(crate) fn router(state: MessagingPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(whatsapp::state, whatsapp::change))
        .routes(routes!(whatsapp::take))
        .routes(routes!(whatsapp::qr))
        .routes(routes!(gmail::callback))
        .with_state(state)
}
