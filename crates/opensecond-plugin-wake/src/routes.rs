//! Typed `OpenApiRouter` endpoints mounted under `/api/plugins/wake/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use opensecond_plugin_sdk::PluginError;
use opensecond_wake::Confusion;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    WakeConfigUpdate, WakeConfigView, WakeConfusionView, WakeEventView, WakeFitResponse,
    WakeRandomView, WakeReceiptView, WakeReceiptsResponse, WakeScoreView, WakeSourceView,
    WakeSummaryResponse, WakeWindowQuery,
};
use crate::gate::GateConfig;
use crate::report;
use crate::service::WakeGateService;
use crate::store::ReceiptRow;

type RouteResult<T> = Result<Json<T>, (StatusCode, Json<ErrorBody>)>;

const DEFAULT_DAYS: u32 = 7;
const MAX_DAYS: u32 = 90;
const DEFAULT_LIMIT: u32 = 200;
const MAX_LIMIT: u32 = 1_000;
const MAX_SOURCES: usize = 50;

pub(crate) fn router(service: WakeGateService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_receipts))
        .routes(routes!(get_fit))
        .routes(routes!(post_config))
        .with_state(service)
}

fn failed(err: &PluginError) -> (StatusCode, Json<ErrorBody>) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        Json(ErrorBody::new(err.to_string())),
    )
}

fn invalid(message: &str) -> (StatusCode, Json<ErrorBody>) {
    (StatusCode::BAD_REQUEST, Json(ErrorBody::new(message)))
}

pub(crate) fn config_view(config: &GateConfig) -> WakeConfigView {
    let thresholds = config.ask.thresholds();
    WakeConfigView {
        mode: config.mode,
        base_cost: config.voc.base_cost,
        quiet_hours_penalty: config.voc.quiet_hours_penalty,
        ask_enabled: config.ask.enabled,
        ask_effort: config.ask.ask_effort,
        act_gain: config.ask.act_gain,
        wrong_act_cost: config.ask.wrong_act_cost,
        miss_cost: config.ask.miss_cost,
        act_threshold: thresholds.act_p,
        ask_threshold: thresholds.ask_alpha,
        forgetting: config.forgetting,
        always_wake_kinds: config.always_wake_kinds.clone(),
        digest_after_secs: config.digest_after_secs,
    }
}

fn window(days: Option<u32>) -> u32 {
    days.unwrap_or(DEFAULT_DAYS).clamp(1, MAX_DAYS)
}

async fn rows_of(
    service: &WakeGateService,
    days: u32,
    limit: u32,
) -> Result<Vec<ReceiptRow>, PluginError> {
    let since = service.now_secs() - i64::from(days) * 86_400;
    service.receipts(since, limit).await
}

fn confusion_view(c: &Confusion) -> WakeConfusionView {
    WakeConfusionView {
        true_wakes: c.true_wakes,
        wasted_wakes: c.wasted_wakes,
        missed: c.missed,
        saved: c.saved,
        precision: c.precision(),
        recall: c.recall(),
    }
}

/// The gate's settings, its shadow scoreboard over the window, and its calibrated sources.
#[utoipa::path(
    get,
    path = "/summary",
    tag = "wake-plugin",
    security(("bearer" = [])),
    params(WakeWindowQuery),
    responses(
        (status = 200, description = "Settings, scoreboard and sources", body = WakeSummaryResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_summary(
    State(service): State<WakeGateService>,
    Query(query): Query<WakeWindowQuery>,
) -> RouteResult<WakeSummaryResponse> {
    let days = window(query.days);
    let rows = rows_of(&service, days, crate::store::MAX_RECEIPTS)
        .await
        .map_err(|e| failed(&e))?;
    let s = report::score(&rows);
    let mut sources = service.sources();
    sources.sort_by(|a, b| {
        (b.acted + b.no_reply)
            .cmp(&(a.acted + a.no_reply))
            .then_with(|| a.source.as_str().cmp(b.source.as_str()))
    });
    Ok(Json(WakeSummaryResponse {
        config: config_view(&service.config()),
        days,
        receipts: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        score: WakeScoreView {
            joined: s.joined,
            replied: s.replied,
            worked: s.worked,
            real_no_reply_rate: s.real_no_reply_rate(),
            would_wake: s.would_wake,
            would_ask: s.would_ask,
            would_defer: s.would_defer,
            would_drop: s.would_drop,
            true_wakes: s.confusion.true_wakes,
            wasted_wakes: s.confusion.wasted_wakes,
            missed: s.confusion.missed,
            saved: s.confusion.saved,
            precision: s.confusion.precision(),
            recall: s.confusion.recall(),
            random_precision: s.random_precision(),
        },
        sources: sources
            .into_iter()
            .take(MAX_SOURCES)
            .map(|stats| WakeSourceView {
                posterior: stats.posterior_p(),
                source: stats.source.as_str().to_owned(),
                acted: stats.acted,
                no_reply: stats.no_reply,
                threshold_offset: stats.threshold_offset,
                change_points: stats.drift.change_points,
            })
            .collect(),
    }))
}

fn receipt_view(row: ReceiptRow) -> WakeReceiptView {
    let r = row.receipt;
    WakeReceiptView {
        id: format!("wake:{}", r.receipt_id),
        room_id: r.room_id,
        at: r.at,
        mode: r.mode,
        verdict: r.verdict.as_str().to_owned(),
        applied: r.applied.as_str().to_owned(),
        override_reason: r.override_reason,
        benefit: r.benefit,
        measured_cost: r.measured_cost,
        base_cost: r.base_cost,
        quiet: r.quiet,
        message_id: row.message_id,
        outcome: row.outcome.map(|o| o.as_str().to_owned()),
        tool_count: row.tool_count,
        events: r
            .events
            .into_iter()
            .map(|e| WakeEventView {
                event_id: e.event_id,
                kind: e.kind,
                decision: e.decision,
                p: e.p,
                alpha: e.alpha,
                benefit: e.benefit,
                threshold: e.cost + e.offset,
                reason: e.reason,
            })
            .collect(),
    }
}

/// The gate's receipts in the window, newest first, each with the real outcome once known.
#[utoipa::path(
    get,
    path = "/receipts",
    tag = "wake-plugin",
    security(("bearer" = [])),
    params(WakeWindowQuery),
    responses(
        (status = 200, description = "The receipts", body = WakeReceiptsResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_receipts(
    State(service): State<WakeGateService>,
    Query(query): Query<WakeWindowQuery>,
) -> RouteResult<WakeReceiptsResponse> {
    let limit = query.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let rows = rows_of(&service, window(query.days), limit)
        .await
        .map_err(|e| failed(&e))?;
    Ok(Json(WakeReceiptsResponse {
        receipts: rows.into_iter().map(receipt_view).collect(),
    }))
}

/// The cost constants that best explain the window's real outcomes, next to the ones in
/// effect, waking on everything and an equal-budget random gate. Nothing changes.
#[utoipa::path(
    get,
    path = "/fit",
    tag = "wake-plugin",
    security(("bearer" = [])),
    params(WakeWindowQuery),
    responses(
        (status = 200, description = "The fit", body = WakeFitResponse),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn get_fit(
    State(service): State<WakeGateService>,
    Query(query): Query<WakeWindowQuery>,
) -> RouteResult<WakeFitResponse> {
    let days = window(query.days);
    let rows = rows_of(&service, days, crate::store::MAX_RECEIPTS)
        .await
        .map_err(|e| failed(&e))?;
    let config = service.config();
    let fit = report::fit(&rows, config.voc.base_cost, config.voc.quiet_hours_penalty);
    Ok(Json(WakeFitResponse {
        days,
        samples: u64::try_from(report::samples(&rows).len()).unwrap_or(u64::MAX),
        current_base_cost: config.voc.base_cost,
        current_quiet_hours_penalty: config.voc.quiet_hours_penalty,
        base_cost: fit.base_cost,
        quiet_hours_penalty: fit.quiet_hours_penalty,
        current: confusion_view(&fit.current),
        fitted: confusion_view(&fit.fitted),
        wake_all: confusion_view(&fit.wake_all),
        random: WakeRandomView {
            precision: fit.random.precision,
            recall: fit.random.recall,
            expected_loss: fit.random.expected_loss,
        },
        current_loss: fit.current_loss,
        fitted_loss: fit.fitted_loss,
    }))
}

fn in_range(value: Option<f64>, low: f64, high: f64, name: &str) -> Result<(), String> {
    match value {
        Some(v) if !(v.is_finite() && (low..=high).contains(&v)) => {
            Err(format!("{name} must be between {low} and {high}"))
        }
        _ => Ok(()),
    }
}

/// `update` applied to `config`, or why it can't be.
pub(crate) fn updated(
    config: &GateConfig,
    update: &WakeConfigUpdate,
) -> Result<GateConfig, String> {
    in_range(update.base_cost, 0.1, 50.0, "baseCost")?;
    in_range(update.quiet_hours_penalty, 0.0, 100.0, "quietHoursPenalty")?;
    in_range(update.ask_effort, 0.0, 100.0, "askEffort")?;
    in_range(update.act_gain, 0.0, 100.0, "actGain")?;
    in_range(update.wrong_act_cost, 0.0, 100.0, "wrongActCost")?;
    in_range(update.miss_cost, 0.0, 100.0, "missCost")?;
    if let Some(kinds) = &update.always_wake_kinds
        && (kinds.len() > 64 || kinds.iter().any(|k| k.is_empty() || k.len() > 40))
    {
        return Err("alwaysWakeKinds: at most 64 kinds of 1 to 40 characters".to_owned());
    }
    let mut next = config.clone();
    if let Some(mode) = update.mode {
        next.mode = mode;
    }
    if let Some(v) = update.base_cost {
        next.voc.base_cost = v;
    }
    if let Some(v) = update.quiet_hours_penalty {
        next.voc.quiet_hours_penalty = v;
    }
    if let Some(v) = update.ask_enabled {
        next.ask.enabled = v;
    }
    if let Some(v) = update.ask_effort {
        next.ask.ask_effort = v;
    }
    if let Some(v) = update.act_gain {
        next.ask.act_gain = v;
    }
    if let Some(v) = update.wrong_act_cost {
        next.ask.wrong_act_cost = v;
    }
    if let Some(v) = update.miss_cost {
        next.ask.miss_cost = v;
    }
    if let Some(v) = update.forgetting {
        next.forgetting = v;
    }
    if let Some(kinds) = &update.always_wake_kinds {
        next.always_wake_kinds.clone_from(kinds);
    }
    Ok(next)
}

/// Changes the gate's settings: its mode (off, shadow or active), its cost constants, the
/// Ask outcome, forgetting, and the kinds that always wake. Calibration is kept.
#[utoipa::path(
    post,
    path = "/config",
    tag = "wake-plugin",
    security(("bearer" = [])),
    request_body = WakeConfigUpdate,
    responses(
        (status = 200, description = "The settings now", body = WakeConfigView),
        (status = 400, description = "A value is out of range", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
    )
)]
async fn post_config(
    State(service): State<WakeGateService>,
    Json(update): Json<WakeConfigUpdate>,
) -> RouteResult<WakeConfigView> {
    let next = updated(&service.config(), &update).map_err(|e| invalid(&e))?;
    service.set_config(next).await.map_err(|e| failed(&e))?;
    Ok(Json(config_view(&service.config())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gate::WakeMode;

    #[test]
    fn config_updates_are_checked_and_applied() {
        let config = GateConfig::default();
        let next = updated(
            &config,
            &WakeConfigUpdate {
                mode: Some(WakeMode::Active),
                base_cost: Some(3.5),
                ..WakeConfigUpdate::default()
            },
        )
        .unwrap();
        assert_eq!(next.mode, WakeMode::Active);
        assert!((next.voc.base_cost - 3.5).abs() < f64::EPSILON);
        assert_eq!(next.always_wake_kinds, config.always_wake_kinds);
        let bad = WakeConfigUpdate {
            base_cost: Some(f64::NAN),
            ..WakeConfigUpdate::default()
        };
        assert!(updated(&config, &bad).is_err());
    }
}
