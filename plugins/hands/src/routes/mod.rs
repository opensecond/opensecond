//! Browser, Chrome, and Mac HTTP routes exposed by the Hands plugin.

use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::HandsPluginState;

mod browser;
mod mac;

/// Builds the full-path `OpenApiRouter` for all 13 Hands plugin routes.
pub(crate) fn router(state: HandsPluginState) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(mac::mac))
        .routes(routes!(mac::lock))
        .routes(routes!(browser::session))
        .routes(routes!(browser::frame))
        .routes(routes!(browser::input))
        .routes(routes!(browser::upload))
        .routes(routes!(browser::chrome))
        .routes(routes!(browser::chrome_discovered))
        .routes(routes!(browser::chrome_ws))
        .routes(routes!(browser::pair_page))
        .routes(routes!(browser::pair_status))
        .routes(routes!(browser::opensecond_extension_zip))
        .routes(routes!(browser::emberhut_extension_zip))
        .with_state(state)
}
