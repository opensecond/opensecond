//! Typed `OpenApiRouter` endpoints mounted under `/api/plugins/beliefs/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use opensecond_plugin_sdk::PluginError;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    BeliefsConfigRequest, BeliefsSummary, ReceiptView, ReceiptsQuery, ReceiptsResponse,
    SettledView, SweepRequest, SweepResponse, WatchedAskView,
};
use crate::service::BeliefsService;

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

const DEFAULT_RECEIPTS: u64 = 50;

pub(crate) fn router(service: BeliefsService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_receipts))
        .routes(routes!(post_sweep))
        .routes(routes!(post_config))
        .with_state(service)
}

fn failed(err: &PluginError) -> (StatusCode, Json<ErrorBody>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new(err.to_string())),
    )
}

async fn summary_of(service: &BeliefsService) -> Result<BeliefsSummary, PluginError> {
    let (asks, chat_beliefs, held_claims) = service.summary().await?;
    Ok(BeliefsSummary {
        close_stale_asks: service.close_stale_asks().await?,
        watched_asks: asks
            .into_iter()
            .map(|(task_id, label, waits_on)| WatchedAskView {
                task_id,
                label,
                waits_on,
            })
            .collect(),
        chat_beliefs,
        held_claims,
    })
}

/// The asks watched and what each waits on, and what chat grounding holds.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "beliefs-plugin",
    security(("bearer" = [])),
    responses(
        (status = 200, description = "Watched asks and chat belief counts", body = BeliefsSummary),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(State(service): State<BeliefsService>) -> RouteResult<BeliefsSummary> {
    summary_of(&service).await.map(Json).map_err(|e| failed(&e))
}

/// What became of the asks found settled, newest first.
#[utoipa::path(
    get,
    path = "/receipts",
    tag = "beliefs-plugin",
    security(("bearer" = [])),
    params(ReceiptsQuery),
    responses(
        (status = 200, description = "The latest receipts", body = ReceiptsResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_receipts(
    State(service): State<BeliefsService>,
    Query(query): Query<ReceiptsQuery>,
) -> RouteResult<ReceiptsResponse> {
    let receipts = service
        .receipts(query.limit.unwrap_or(DEFAULT_RECEIPTS))
        .await
        .map_err(|e| failed(&e))?;
    Ok(Json(ReceiptsResponse {
        receipts: receipts
            .into_iter()
            .map(|r| ReceiptView {
                task_id: r.task_id,
                outcome: r.outcome,
                label: r.label,
                note: r.note,
                at: r.at_secs,
            })
            .collect(),
    }))
}

/// Watches every ask waiting now and settles what is settled (a dry run only says what would
/// be).
#[utoipa::path(
    post,
    path = "/sweep",
    tag = "beliefs-plugin",
    security(("bearer" = [])),
    request_body = SweepRequest,
    responses(
        (status = 200, description = "What the sweep came to", body = SweepResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_sweep(
    State(service): State<BeliefsService>,
    Json(request): Json<SweepRequest>,
) -> RouteResult<SweepResponse> {
    let report = service
        .sweep(request.dry_run)
        .await
        .map_err(|e| failed(&e))?;
    Ok(Json(SweepResponse {
        waiting: report.waiting,
        watched: report.watched,
        settled: report
            .settled
            .into_iter()
            .map(|s| SettledView {
                task_id: s.task.get(),
                label: s.label,
                reasons: s.reasons,
                structured: s.structured,
            })
            .collect(),
        withdrawn: report.withdrawn,
    }))
}

/// Turns taking settled asks down on or off (off: they are only receipted).
#[utoipa::path(
    post,
    path = "/config",
    tag = "beliefs-plugin",
    security(("bearer" = [])),
    request_body = BeliefsConfigRequest,
    responses(
        (status = 200, description = "The summary with the new setting", body = BeliefsSummary),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<BeliefsService>,
    Json(request): Json<BeliefsConfigRequest>,
) -> RouteResult<BeliefsSummary> {
    service
        .set_close_stale_asks(request.close_stale_asks)
        .await
        .map_err(|e| failed(&e))?;
    summary_of(&service).await.map(Json).map_err(|e| failed(&e))
}
