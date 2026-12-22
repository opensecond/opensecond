//! Typed `OpenApiRouter` endpoints mounted under `/api/plugins/wake/*`.

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use opensecond_api::error::ErrorBody;
use opensecond_plugin_sdk::PluginError;
use opensecond_wake::{Confusion, FitConfig, ForgettingConfig, confusion, fit_cost_constants};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;

use crate::dto::{
    WakeConfigUpdate, WakeConfigView, WakeConfusionView, WakeEventView, WakeFitApplyRequest,
    WakeFitApplyResponse, WakeFitResponse, WakeRandomView, WakeReceiptView, WakeReceiptsResponse,
    WakeScoreView, WakeSummaryResponse, WakeWindowQuery,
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
const MIN_APPLY_SAMPLES: u64 = 20;
const MAX_APPLY_SAMPLES: u64 = 10_000;

pub(crate) fn router(service: WakeGateService) -> OpenApiRouter<()> {
    OpenApiRouter::new()
        .routes(routes!(get_summary))
        .routes(routes!(get_receipts))
        .routes(routes!(get_fit))
        .routes(routes!(post_fit_apply))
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

fn unprocessable(message: &str) -> (StatusCode, Json<ErrorBody>) {
    (
        StatusCode::UNPROCESSABLE_ENTITY,
        Json(ErrorBody::new(message)),
    )
}

pub(crate) fn config_view(config: &GateConfig) -> WakeConfigView {
    let thresholds = config.ask.thresholds();
    let forgetting = ForgettingConfig::default();
    let fit = FitConfig::default();
    WakeConfigView {
        mode: config.mode,
        base_cost: config.voc.base_cost,
        quiet_hours_penalty: config.voc.quiet_hours_penalty,
        ask_enabled: config.ask.enabled,
        ask_effort: config.ask.ask_effort,
        act_gain: config.ask.act_gain,
        wrong_act_cost: config.ask.wrong_act_cost,
        miss_cost: config.ask.miss_cost,
        ask_min_stakes: config.ask.min_stakes,
        act_threshold: thresholds.act_p,
        ask_threshold: thresholds.ask_alpha,
        forgetting: config.forgetting,
        forgetting_half_life_secs: if config.forgetting {
            forgetting.half_life_secs
        } else {
            0.0
        },
        cusum_threshold: if config.forgetting {
            forgetting.cusum_threshold
        } else {
            0.0
        },
        always_wake_kinds: config.always_wake_kinds.clone(),
        digest_after_secs: config.digest_after_secs,
        min_fit_samples: u64::try_from(fit.min_samples).unwrap_or(MIN_APPLY_SAMPLES),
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
    let sources = service.source_views(MAX_SOURCES);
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
            applied_ask: s.applied_ask,
            ask_replied: s.ask_replied,
            ask_no_reply: s.ask_no_reply,
            true_wakes: s.confusion.true_wakes,
            wasted_wakes: s.confusion.wasted_wakes,
            missed: s.confusion.missed,
            saved: s.confusion.saved,
            precision: s.confusion.precision(),
            recall: s.confusion.recall(),
            random_precision: s.random_precision(),
        },
        sources,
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
    let fit_samples = report::samples(&rows);
    let (daytime_samples, quiet_samples) = report::sample_counts(&fit_samples);
    let fit_cfg = FitConfig::default();
    let fit = fit_cost_constants(
        &fit_samples,
        config.voc.base_cost,
        config.voc.quiet_hours_penalty,
        &fit_cfg,
    );
    Ok(Json(WakeFitResponse {
        days,
        samples: u64::try_from(fit_samples.len()).unwrap_or(u64::MAX),
        min_samples: u64::try_from(fit_cfg.min_samples).unwrap_or(MIN_APPLY_SAMPLES),
        daytime_samples,
        quiet_samples,
        can_apply: fit.base_cost.is_some() || fit.quiet_hours_penalty.is_some(),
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

#[expect(
    clippy::cast_precision_loss,
    reason = "receipt sample counts are far below 2^52"
)]
fn candidate_loss(cfg: &FitConfig, conf: &Confusion) -> f64 {
    cfg.lambda_fp * (conf.wasted_wakes as f64) + cfg.lambda_fn * (conf.missed as f64)
}

struct FitApplyPlan {
    next_config: GateConfig,
    response: WakeFitApplyResponse,
}

fn evaluate_fit_apply(
    config: &GateConfig,
    rows: &[ReceiptRow],
    req: &WakeFitApplyRequest,
    days: u32,
) -> Result<FitApplyPlan, (StatusCode, Json<ErrorBody>)> {
    let default_min = u64::try_from(FitConfig::default().min_samples).unwrap_or(MIN_APPLY_SAMPLES);
    let min_samples = req.min_samples.unwrap_or(default_min);
    if !(MIN_APPLY_SAMPLES..=MAX_APPLY_SAMPLES).contains(&min_samples) {
        return Err(invalid("minSamples must be between 20 and 10000"));
    }
    let apply_base = req.apply_base_cost.unwrap_or(true);
    let apply_quiet = req.apply_quiet_hours_penalty.unwrap_or(true);
    if !apply_base && !apply_quiet {
        return Err(invalid(
            "at least one of applyBaseCost or applyQuietHoursPenalty must be true",
        ));
    }

    let fit_samples = report::samples(rows);
    let (daytime_samples, quiet_samples) = report::sample_counts(&fit_samples);
    let fit_cfg = FitConfig {
        min_samples: usize::try_from(min_samples).unwrap_or(usize::MAX),
        ..FitConfig::default()
    };
    let prev_base = config.voc.base_cost;
    let prev_quiet = config.voc.quiet_hours_penalty;
    let fit = fit_cost_constants(&fit_samples, prev_base, prev_quiet, &fit_cfg);

    let applied_base = apply_base.then_some(fit.base_cost).flatten();
    let applied_quiet = apply_quiet.then_some(fit.quiet_hours_penalty).flatten();
    if applied_base.is_none() && applied_quiet.is_none() {
        return Err(unprocessable(&format!(
            "fit requires at least {min_samples} labelled samples (observed daytime={daytime_samples}, quiet={quiet_samples})"
        )));
    }

    let candidate_base = applied_base.unwrap_or(prev_base);
    let candidate_quiet = applied_quiet.unwrap_or(prev_quiet);
    let candidate_conf = confusion(&fit_samples, candidate_base, candidate_quiet);
    let candidate_loss_val = candidate_loss(&fit_cfg, &candidate_conf);
    if req.require_improvement.unwrap_or(true) && candidate_loss_val > fit.current_loss + 1e-9 {
        return Err(unprocessable(&format!(
            "fitted constants did not reduce loss (current={:.3}, candidate={candidate_loss_val:.3})",
            fit.current_loss
        )));
    }

    let mut next_config = config.clone();
    next_config.voc.base_cost = candidate_base;
    next_config.voc.quiet_hours_penalty = candidate_quiet;
    let view = config_view(&next_config);
    Ok(FitApplyPlan {
        next_config,
        response: WakeFitApplyResponse {
            applied: true,
            days,
            samples: u64::try_from(fit_samples.len()).unwrap_or(u64::MAX),
            min_samples,
            applied_base_cost: applied_base,
            applied_quiet_hours_penalty: applied_quiet,
            previous_base_cost: prev_base,
            previous_quiet_hours_penalty: prev_quiet,
            current_loss: fit.current_loss,
            fitted_loss: candidate_loss_val,
            config: view,
        },
    })
}

/// Fits `base_cost` and `quiet_hours_penalty` over the window and applies them safely once the
/// sample-count floor and loss improvement guards pass.
#[utoipa::path(
    post,
    path = "/fit/apply",
    tag = "wake-plugin",
    security(("bearer" = [])),
    request_body = WakeFitApplyRequest,
    responses(
        (status = 200, description = "Fitted cost constants applied", body = WakeFitApplyResponse),
        (status = 400, description = "Invalid fit/apply parameters", body = ErrorBody),
        (status = 401, description = "Sign-in is enforced and there is no session", body = ErrorBody),
        (status = 422, description = "Insufficient labelled samples or non-improving fit", body = ErrorBody),
    )
)]
async fn post_fit_apply(
    State(service): State<WakeGateService>,
    Json(req): Json<WakeFitApplyRequest>,
) -> RouteResult<WakeFitApplyResponse> {
    let days = window(req.days);
    let rows = rows_of(&service, days, crate::store::MAX_RECEIPTS)
        .await
        .map_err(|e| failed(&e))?;
    let plan = evaluate_fit_apply(&service.config(), &rows, &req, days)?;
    service
        .set_config(plan.next_config)
        .await
        .map_err(|e| failed(&e))?;
    Ok(Json(plan.response))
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
    in_range(update.ask_min_stakes, 0.0, 100.0, "askMinStakes")?;
    if let Some(secs) = update.digest_after_secs
        && !(60..=86_400).contains(&secs)
    {
        return Err("digestAfterSecs must be between 60 and 86400".to_owned());
    }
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
    if let Some(v) = update.ask_min_stakes {
        next.ask.min_stakes = v;
    }
    if let Some(v) = update.forgetting {
        next.forgetting = v;
    }
    if let Some(kinds) = &update.always_wake_kinds {
        next.always_wake_kinds.clone_from(kinds);
    }
    if let Some(secs) = update.digest_after_secs {
        next.digest_after_secs = secs;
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
    use crate::gate::{Applied, GateReceipt, Outcome, Verdict, WakeMode};

    #[test]
    fn config_updates_are_checked_and_applied() {
        let config = GateConfig::default();
        assert_eq!(config.mode, WakeMode::Active);
        let next = updated(
            &config,
            &WakeConfigUpdate {
                mode: Some(WakeMode::Shadow),
                base_cost: Some(3.5),
                ask_min_stakes: Some(4.0),
                digest_after_secs: Some(7_200),
                ..WakeConfigUpdate::default()
            },
        )
        .unwrap();
        assert_eq!(next.mode, WakeMode::Shadow);
        assert!((next.voc.base_cost - 3.5).abs() < f64::EPSILON);
        assert!((next.ask.min_stakes - 4.0).abs() < f64::EPSILON);
        assert_eq!(next.digest_after_secs, 7_200);
        assert_eq!(next.always_wake_kinds, config.always_wake_kinds);
        let bad = WakeConfigUpdate {
            base_cost: Some(f64::NAN),
            ..WakeConfigUpdate::default()
        };
        assert!(updated(&config, &bad).is_err());
        let bad_hold = WakeConfigUpdate {
            digest_after_secs: Some(10),
            ..WakeConfigUpdate::default()
        };
        assert!(updated(&config, &bad_hold).is_err());
    }

    fn receipt_row(benefit: f64, quiet: bool, outcome: Outcome) -> ReceiptRow {
        ReceiptRow {
            receipt: GateReceipt {
                receipt_id: "r".to_owned(),
                room_id: 1,
                at: 0,
                mode: WakeMode::Active,
                verdict: Verdict::Wake,
                applied: Applied::Wake,
                override_reason: None,
                events: Vec::new(),
                benefit,
                measured_cost: 0.0,
                base_cost: 0.5,
                quiet,
                bucket_due: false,
                leases: Vec::new(),
            },
            message_id: Some(1),
            outcome: Some(outcome),
            tool_count: Some(0),
        }
    }

    #[test]
    fn fit_apply_guards_undersampled_invalid_and_applies_sufficient_fits() {
        let config = GateConfig {
            voc: opensecond_wake::VocConfig {
                base_cost: 0.5,
                ..opensecond_wake::VocConfig::default()
            },
            ..GateConfig::default()
        };

        // 400 on invalid min_samples or all-false apply flags
        let err = evaluate_fit_apply(
            &config,
            &[],
            &WakeFitApplyRequest {
                min_samples: Some(5),
                ..WakeFitApplyRequest::default()
            },
            7,
        )
        .err()
        .expect("minSamples < 20 rejected");
        assert_eq!(err.0, StatusCode::BAD_REQUEST);

        let err = evaluate_fit_apply(
            &config,
            &[],
            &WakeFitApplyRequest {
                apply_base_cost: Some(false),
                apply_quiet_hours_penalty: Some(false),
                ..WakeFitApplyRequest::default()
            },
            7,
        )
        .err()
        .expect("all-false flags rejected");
        assert_eq!(err.0, StatusCode::BAD_REQUEST);

        // 422 when under-sampled (fewer than 20 daytime/quiet samples)
        let small = vec![receipt_row(0.2, false, Outcome::NoReply); 5];
        let err = evaluate_fit_apply(&config, &small, &WakeFitApplyRequest::default(), 7)
            .err()
            .expect("undersampled rejected");
        assert_eq!(err.0, StatusCode::UNPROCESSABLE_ENTITY);

        // 200 when 20+ daytime samples clearly prefer a higher base_cost
        let mut rows = Vec::new();
        for _ in 0..15 {
            rows.push(receipt_row(1.0, false, Outcome::NoReply));
        }
        for _ in 0..10 {
            rows.push(receipt_row(8.0, false, Outcome::Replied));
        }
        let plan = evaluate_fit_apply(&config, &rows, &WakeFitApplyRequest::default(), 7)
            .expect("sufficient improving fit applied");
        assert!(plan.response.applied);
        assert!(plan.response.applied_base_cost.is_some());
        assert!(plan.response.fitted_loss <= plan.response.current_loss);
        assert!(
            (plan.next_config.voc.base_cost - plan.response.applied_base_cost.unwrap()).abs()
                < 1e-12
        );

        // Already at optimal constants -> loss does not improve strictly, still <= current_loss;
        // check 422 if fit would regress when current is better.
        let mut optimal = config;
        optimal.voc.base_cost = plan.next_config.voc.base_cost;
        let unchanged = evaluate_fit_apply(&optimal, &rows, &WakeFitApplyRequest::default(), 7)
            .expect("equal loss passes <= check");
        assert!((unchanged.response.fitted_loss - unchanged.response.current_loss).abs() < 1e-9);
    }
}
