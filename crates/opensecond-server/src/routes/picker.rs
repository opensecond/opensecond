//! Thin backward-compatibility HTTP shim for `GET` and `PUT /api/rooms/{id}/picker`.
//!
//! Kept solely for installed Mobile build `10029` (API v1). All state and domain logic live in
//! `ProviderService` (`GET /api/providers`), `ComputeService` (`GET`/`PUT /api/providers/preferences`
//! and `AgentBrain`), `PoolService`, and `continuation::start_afresh_room`
//! (`POST /api/rooms/{id}/session/reset`).

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use opensecond_api::error::ErrorBody;
use opensecond_api::providers::picker::{
    ModelKey, ModelSelection, OptionKind, OptionValue, PickerChange, PickerInstance, PickerModel,
    PickerPage,
};
use opensecond_api::providers::{AccessMode, ProviderInstance};
use opensecond_core::RoomId;
use opensecond_core::compute::{ComputeTarget, CostClass, DriverKind as ComputeDriverKind};
use opensecond_core::providers::models;
use opensecond_core::providers::{DriverKind, ModePolicy, ModeScope, RuntimeMode, descriptor};
use opensecond_db::DbError;

use crate::app::AppState;
use crate::error::ApiError;
use crate::extract::{Invalid, SignedIn, Valid};
use crate::services::compute::ComputeError;
use crate::services::compute::preferences::MAX_FAVORITES;
use crate::services::continuation::{StartAfreshError, start_afresh_room};
use crate::services::ember_model::{ModelChoice, Provider};
use crate::services::providers::mode_policy;

use super::fault;

enum ShimError {
    NoRoom,
    Invalid(String),
    Database(DbError),
}

impl From<DbError> for ShimError {
    fn from(error: DbError) -> Self {
        Self::Database(error)
    }
}

impl From<ComputeError> for ShimError {
    fn from(error: ComputeError) -> Self {
        match error {
            ComputeError::Database(db) => Self::Database(db),
            other => Self::Invalid(other.to_string()),
        }
    }
}

impl From<StartAfreshError> for ShimError {
    fn from(error: StartAfreshError) -> Self {
        match error {
            StartAfreshError::NoRoom => Self::NoRoom,
            StartAfreshError::Database(db) => Self::Database(db),
        }
    }
}

impl ShimError {
    fn into_response(self) -> Response {
        match self {
            Self::NoRoom => refusal(StatusCode::NOT_FOUND, "No such room."),
            Self::Invalid(why) => refusal(StatusCode::BAD_REQUEST, &why),
            Self::Database(db) => fault(db).into_response(),
        }
    }
}

/// The room's picker: every enabled provider instance (the server's, then each runner's) with
/// its models, their options (effort, thinking level) and the access modes it can run with, the
/// owner's favourites, and the room's selection, already clamped to the owner's ceiling.
#[utoipa::path(
    get,
    path = "/api/rooms/{id}/picker",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    responses(
        (status = 200, description = "The room's picker", body = PickerPage),
        (status = 400, description = "Not a room id", body = ErrorBody),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn page(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = parse_room(path) else {
        return refusal(StatusCode::BAD_REQUEST, "A room id is a positive number.");
    };
    match build_page(&app, room).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => error.into_response(),
    }
}

/// Changes the room's selection (from its next message) or the owner's favourites (at most 32).
/// The selection is clamped before it is kept: an option value the model doesn't take becomes
/// its default, and the mode the highest allowed no higher than asked. Answers with the page.
#[utoipa::path(
    put,
    path = "/api/rooms/{id}/picker",
    tag = "rooms",
    security(("bearer" = [])),
    params(("id" = i64, Path, description = "The room's id")),
    request_body = PickerChange,
    responses(
        (status = 200, description = "The room's picker after the change", body = PickerPage),
        (
            status = 400,
            description = "Not a room id, an instance or model the room can't run on, an \
                unknown mode, or more than 32 favourites; nothing was changed",
            body = ErrorBody
        ),
        (status = 401, description = "No signed-in device (in either auth mode)", body = ErrorBody),
        (status = 404, description = "No such room", body = ErrorBody),
    )
)]
pub(super) async fn change(
    State(app): State<AppState>,
    device: Result<SignedIn, ApiError>,
    path: Result<Path<i64>, PathRejection>,
    body: Result<Valid<PickerChange>, Invalid>,
) -> Response {
    if let Err(error) = SignedIn::acting(device) {
        return error.into_response();
    }
    let Some(room) = parse_room(path) else {
        return refusal(StatusCode::BAD_REQUEST, "A room id is a positive number.");
    };
    let change = match body {
        Ok(Valid(change)) => change,
        Err(error) => return error.into_response(),
    };
    match apply_change(&app, room, &change).await {
        Ok(page) => Json(page).into_response(),
        Err(error) => error.into_response(),
    }
}

async fn ensure_room(app: &AppState, room: RoomId) -> Result<(), ShimError> {
    if app.compute().db().rooms().get(room).await?.is_some() {
        Ok(())
    } else {
        Err(ShimError::NoRoom)
    }
}

async fn build_page(app: &AppState, room: RoomId) -> Result<PickerPage, ShimError> {
    ensure_room(app, room).await?;
    let policy = mode_policy(&app.compute().db().settings()).await;
    let enabled = enabled_instances(app).await;
    page_of(app, room, &enabled, policy).await
}

async fn apply_change(
    app: &AppState,
    room: RoomId,
    change: &PickerChange,
) -> Result<PickerPage, ShimError> {
    ensure_room(app, room).await?;
    app.compute()
        .update_ui_preferences(
            change.favorites.as_deref(),
            change.model_order.as_ref(),
            change.hidden_models.as_deref(),
        )
        .await?;
    let policy = mode_policy(&app.compute().db().settings()).await;
    let enabled = enabled_instances(app).await;
    if let Some(asked) = &change.selection {
        apply_selection(app, room, asked, &enabled, policy).await?;
    }
    if change.start_afresh {
        let db = app.compute().db();
        start_afresh_room(
            room,
            &db.rooms(),
            &db.settings(),
            app.room_context(),
            app.talk().assistant(),
            app.compute(),
            app.pools(),
            app.clock(),
        )
        .await?;
    }
    page_of(app, room, &enabled, policy).await
}

async fn enabled_instances(app: &AppState) -> Vec<ProviderInstance> {
    app.providers()
        .page_cached()
        .await
        .instances
        .into_iter()
        .filter(|i| i.enabled)
        .collect()
}

async fn page_of(
    app: &AppState,
    room: RoomId,
    enabled: &[ProviderInstance],
    policy: ModePolicy,
) -> Result<PickerPage, ShimError> {
    let (kept_favorites, model_order, hidden_models) = app.compute().ui_preferences().await;
    let mut favorites: Vec<ModelKey> = Vec::new();
    for fav in kept_favorites {
        let known = enabled
            .iter()
            .any(|i| i.id == fav.instance_id && i.models.iter().any(|m| m.id == fav.model));
        if known && !favorites.contains(&fav) && favorites.len() < MAX_FAVORITES {
            favorites.push(fav);
        }
    }
    let instances = enabled
        .iter()
        .map(|inst| to_picker_instance(inst, &model_order, &hidden_models))
        .collect();
    let pools = app.pools().picker_pools().await?;
    let selection = resolve_selection(app, room, enabled, policy).await?;
    Ok(PickerPage {
        instances,
        pools,
        favorites,
        model_order,
        hidden_models,
        selection,
        ceiling: AccessMode::from(policy.rooms.word()),
    })
}

async fn apply_selection(
    app: &AppState,
    room: RoomId,
    asked: &ModelSelection,
    enabled: &[ProviderInstance],
    policy: ModePolicy,
) -> Result<(), ShimError> {
    let inst = enabled
        .iter()
        .find(|i| i.id == asked.instance_id)
        .ok_or_else(|| {
            ShimError::Invalid(format!(
                "No enabled provider {} can run this room.",
                asked.instance_id
            ))
        })?;
    let model = inst
        .models
        .iter()
        .find(|m| m.id == asked.model)
        .ok_or_else(|| {
            ShimError::Invalid(format!("{} is not a model of {}.", asked.model, inst.label))
        })?;
    let mode = match &asked.mode {
        Some(word) => Some(RuntimeMode::parse(word.as_str()).ok_or_else(|| {
            ShimError::Invalid(format!("{} is not an access mode.", word.as_str()))
        })?),
        None => None,
    };
    let selection = clamped(inst, model, &asked.options, mode, policy);
    let options_map: BTreeMap<String, String> = selection
        .options
        .iter()
        .filter(|o| !o.id.trim().is_empty() && !o.value.trim().is_empty())
        .map(|o| (o.id.trim().to_owned(), o.value.trim().to_owned()))
        .collect();
    let effort = selection
        .options
        .iter()
        .find(|o| o.id == models::REASONING)
        .map(|o| o.value.as_str());
    let driver = DriverKind::from(inst.driver.as_str());
    let (provider, applied, account) = choice_for_driver(app, inst, &driver, &model.id, effort)?;
    let before = app.ember_models().of(room).await?.map(|(c, _)| c);
    let core_driver = opensecond_core::compute::driver_to_compute(&driver);
    let target = app
        .compute()
        .target_from_picker_selection(&inst.id, Some(&inst.device), &applied, options_map.clone())
        .await?
        .unwrap_or_else(|| synthesize_target(inst, core_driver, &applied, options_map.clone()));
    let clamped_mode = selection
        .mode
        .as_ref()
        .and_then(|m| RuntimeMode::parse(m.as_str()));
    app.compute()
        .set_room_chat_target(room, target, options_map, clamped_mode)
        .await?;
    let next_choice = ModelChoice {
        provider,
        model: applied,
        account,
    };
    app.ember_models()
        .announce_transition(room, before.as_ref(), &next_choice)
        .await?;
    Ok(())
}

fn choice_for_driver(
    app: &AppState,
    inst: &ProviderInstance,
    driver: &DriverKind,
    model_id: &str,
    effort: Option<&str>,
) -> Result<(Provider, String, Option<String>), ShimError> {
    match driver {
        DriverKind::Acp => {
            let ids = app.providers().raw_acp_model_ids(inst);
            Ok((
                Provider::Gemini,
                models::acp_model_at(model_id, effort, &ids),
                None,
            ))
        }
        DriverKind::Claude | DriverKind::Http | DriverKind::Codex | DriverKind::OpenCode => {
            Ok((Provider::Claude, model_id.to_owned(), Some(inst.id.clone())))
        }
        DriverKind::Other(_) => Err(ShimError::Invalid(format!(
            "{} can't run a room yet.",
            inst.label
        ))),
    }
}

fn synthesize_target(
    inst: &ProviderInstance,
    core_driver: ComputeDriverKind,
    applied: &str,
    options: BTreeMap<String, String>,
) -> ComputeTarget {
    let family = match core_driver {
        ComputeDriverKind::Claude | ComputeDriverKind::Http => "claude".to_owned(),
        ComputeDriverKind::Codex => "codex:~/.codex".to_owned(),
        ComputeDriverKind::OpenCode => "opencode:local".to_owned(),
        ComputeDriverKind::Acp => format!("acp:{}", inst.id),
    };
    ComputeTarget {
        device: inst.device.clone(),
        instance_id: inst.id.clone(),
        driver: core_driver,
        continuation_family: family,
        model: applied.to_owned(),
        options,
        cost_class: CostClass::IncludedQuota,
        supports_native_swarm: matches!(core_driver, ComputeDriverKind::Claude),
        supports_guarded_gate: true,
    }
}

async fn resolve_selection(
    app: &AppState,
    room: RoomId,
    enabled: &[ProviderInstance],
    policy: ModePolicy,
) -> Result<Option<ModelSelection>, ShimError> {
    if let Ok(Some(resolved)) = app.compute().resolve_room_chat(room).await {
        let target = &resolved.decision.selected;
        if let Some(inst) = enabled
            .iter()
            .find(|i| i.id == target.instance_id && i.device == target.device)
            .or_else(|| enabled.iter().find(|i| i.id == target.instance_id))
        {
            let mut opts: Vec<OptionValue> = resolved
                .options
                .iter()
                .map(|(id, value)| OptionValue {
                    id: id.clone(),
                    value: value.clone(),
                })
                .collect();
            let matched = match_model(inst, &target.model).or_else(|| {
                (!resolved.has_own_target).then(|| {
                    inst.models
                        .iter()
                        .find(|m| m.is_default)
                        .or_else(|| inst.models.first())
                        .map(|m| (m, None))
                })?
            });
            if let Some((model, folded_level)) = matched {
                if let Some(level) = folded_level
                    && !opts.iter().any(|o| o.id == models::REASONING)
                {
                    opts.push(OptionValue {
                        id: models::REASONING.to_owned(),
                        value: level,
                    });
                }
                return Ok(Some(clamped(inst, model, &opts, resolved.mode, policy)));
            }
        }
    }
    let Some((current, _)) = app.ember_models().of(room).await? else {
        return Ok(None);
    };
    Ok(from_choice(&current, enabled)
        .map(|(inst, model, options)| clamped(inst, model, &options, None, policy)))
}

fn match_model<'a>(
    inst: &'a ProviderInstance,
    id: &str,
) -> Option<(&'a PickerModel, Option<String>)> {
    if let Some(exact) = inst.models.iter().find(|m| m.id == id) {
        return Some((exact, None));
    }
    inst.models.iter().find_map(|m| {
        let level = id.strip_prefix(&m.id)?.strip_prefix('-')?;
        let takes = m
            .options
            .iter()
            .any(|opt| opt.id == models::REASONING && opt.choices.iter().any(|c| c.value == level));
        takes.then_some((m, Some(level.to_owned())))
    })
}

fn from_choice<'a>(
    choice: &ModelChoice,
    enabled: &'a [ProviderInstance],
) -> Option<(&'a ProviderInstance, &'a PickerModel, Vec<OptionValue>)> {
    match choice.provider {
        Provider::Gemini => enabled
            .iter()
            .filter(|i| DriverKind::from(i.driver.as_str()) == DriverKind::Acp)
            .find_map(|inst| {
                let (model, level) = match_model(inst, &choice.model)?;
                let opts = level.map_or_default(|value| {
                    vec![OptionValue {
                        id: models::REASONING.to_owned(),
                        value,
                    }]
                });
                Some((inst, model, opts))
            }),
        Provider::Claude => {
            let selectable = |i: &&ProviderInstance| {
                let d = DriverKind::from(i.driver.as_str());
                d.is_account() || matches!(d, DriverKind::Codex | DriverKind::OpenCode)
            };
            let on = |i: &'a ProviderInstance| {
                i.models
                    .iter()
                    .find(|m| m.id == choice.model)
                    .map(|m| (i, m, Vec::new()))
            };
            choice
                .account
                .as_deref()
                .and_then(|id| enabled.iter().filter(selectable).find(|i| i.id == id))
                .and_then(on)
                .or_else(|| enabled.iter().filter(selectable).find_map(on))
        }
    }
}

fn clamped(
    inst: &ProviderInstance,
    model: &PickerModel,
    asked: &[OptionValue],
    mode: Option<RuntimeMode>,
    policy: ModePolicy,
) -> ModelSelection {
    let options: Vec<OptionValue> = model
        .options
        .iter()
        .filter_map(|spec| {
            let given = asked.iter().find(|o| o.id == spec.id).map(|o| &o.value);
            let valid = match &spec.kind {
                OptionKind::Select => given.filter(|v| spec.choices.iter().any(|c| &c.value == *v)),
                OptionKind::Boolean => given.filter(|v| matches!(v.as_str(), "true" | "false")),
                _ => None,
            };
            valid
                .cloned()
                .or_else(|| spec.default.clone())
                .map(|value| OptionValue {
                    id: spec.id.clone(),
                    value,
                })
        })
        .collect();
    let driver = DriverKind::from(inst.driver.as_str());
    let driver_modes: Vec<RuntimeMode> =
        descriptor(&driver).map_or_else(Vec::new, |d| d.modes.to_vec());
    let instance_modes: Vec<RuntimeMode> = inst
        .modes
        .iter()
        .filter_map(|m| RuntimeMode::parse(m.as_str()))
        .collect();
    let effective = policy.effective(ModeScope::Room, mode, &driver_modes, &instance_modes);
    ModelSelection {
        instance_id: inst.id.clone(),
        model: model.id.clone(),
        options,
        mode: effective.map(|m| AccessMode::from(m.word())),
    }
}

fn to_picker_instance(
    inst: &ProviderInstance,
    model_order: &BTreeMap<String, Vec<String>>,
    hidden_models: &[ModelKey],
) -> PickerInstance {
    let mut models = inst.models.clone();
    models.retain(|model| {
        !hidden_models
            .iter()
            .any(|hidden| hidden.instance_id == inst.id && hidden.model == model.id)
    });
    if let Some(ordered_ids) = model_order.get(&inst.id) {
        models.sort_by_key(|m| {
            ordered_ids
                .iter()
                .position(|wanted| wanted == &m.id)
                .unwrap_or(usize::MAX)
        });
    }
    PickerInstance {
        id: inst.id.clone(),
        driver: inst.driver.clone(),
        device: inst.device.clone(),
        label: inst.label.clone(),
        initials: inst.initials.clone(),
        accent: inst.accent.clone(),
        auth: inst.health.auth.clone(),
        available: inst.available.unwrap_or(false),
        why: inst.why.clone(),
        models,
        modes: inst.mode_choices.clone(),
    }
}

fn parse_room(path: Result<Path<i64>, PathRejection>) -> Option<RoomId> {
    let Path(id) = path.ok()?;
    (id > 0).then(|| RoomId::new(id))
}

fn refusal(status: StatusCode, error: &str) -> Response {
    (
        status,
        Json(ErrorBody {
            ok: Some(false),
            ..ErrorBody::new(error)
        }),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use opensecond_api::providers::picker::{ModelOptionSpec, OptionRole};
    use opensecond_api::providers::{
        Choice, ProviderAuth, ProviderDriver, ProviderHealth, ProviderSource,
    };

    use super::*;

    fn instance(
        driver: ProviderDriver,
        offered: Vec<PickerModel>,
        access_modes: Vec<AccessMode>,
    ) -> ProviderInstance {
        ProviderInstance {
            id: "dsh".to_owned(),
            driver,
            continuation_family: String::new(),
            device: "pc".to_owned(),
            label: "Dev shell".to_owned(),
            initials: "DS".to_owned(),
            accent: None,
            enabled: true,
            order: None,
            groups: Vec::new(),
            groups_only: false,
            opt_in: false,
            used_5h: None,
            used_7d: None,
            limited_until: None,
            limited_why: None,
            health: ProviderHealth {
                auth: ProviderAuth::Unknown,
                ..ProviderHealth::default()
            },
            source: ProviderSource::Runner,
            config: BTreeMap::new(),
            secrets: BTreeMap::new(),
            env: Vec::new(),
            modes: access_modes,
            registry: None,
            models: offered,
            available: Some(true),
            why: None,
            mode_choices: Vec::new(),
        }
    }

    fn val(id: &str, v: &str) -> OptionValue {
        OptionValue {
            id: id.to_owned(),
            value: v.to_owned(),
        }
    }

    #[test]
    fn a_selection_is_clamped_to_its_model_and_the_ceiling() {
        let model = PickerModel {
            id: "claude-opus-5-5".to_owned(),
            name: "Claude Opus 5.5".to_owned(),
            short_name: "Opus 5.5".to_owned(),
            is_default: true,
            options: vec![ModelOptionSpec {
                kind: OptionKind::Select,
                id: "effort".to_owned(),
                label: "Effort".to_owned(),
                role: Some(OptionRole::Reasoning),
                choices: ["low", "medium", "high", "xhigh", "max"]
                    .into_iter()
                    .map(|v| Choice {
                        value: v.to_owned(),
                        label: v.to_owned(),
                    })
                    .collect(),
                default: Some("high".to_owned()),
            }],
        };
        let claude = instance(ProviderDriver::Claude, vec![model.clone()], Vec::new());
        let policy = ModePolicy {
            rooms: RuntimeMode::Auto,
            agents: RuntimeMode::AutoEdits,
        };
        let s = clamped(
            &claude,
            &model,
            &[val("effort", "ludicrous")],
            Some(RuntimeMode::Full),
            policy,
        );
        assert_eq!(s.options, [val("effort", "high")]);
        assert_eq!(s.mode, Some(AccessMode::Auto));
        let narrow = instance(
            ProviderDriver::Claude,
            vec![model.clone()],
            vec![AccessMode::Supervised, AccessMode::AutoEdits],
        );
        let s = clamped(
            &narrow,
            &model,
            &[],
            Some(RuntimeMode::Full),
            ModePolicy::default(),
        );
        assert_eq!(s.mode, Some(AccessMode::AutoEdits));
    }

    #[test]
    fn a_leveled_acp_choice_reads_as_its_model_at_that_level() {
        let model = PickerModel {
            id: "gemini-4-neon".to_owned(),
            name: "Gemini 4 Neon".to_owned(),
            short_name: "4 Neon".to_owned(),
            is_default: true,
            options: vec![ModelOptionSpec {
                kind: OptionKind::Select,
                id: "effort".to_owned(),
                label: "Thinking level".to_owned(),
                role: Some(OptionRole::Reasoning),
                choices: ["low", "high"]
                    .into_iter()
                    .map(|v| Choice {
                        value: v.to_owned(),
                        label: v.to_owned(),
                    })
                    .collect(),
                default: Some("high".to_owned()),
            }],
        };
        let acps = [instance(ProviderDriver::Acp, vec![model], Vec::new())];
        let choice = ModelChoice {
            provider: Provider::Gemini,
            model: "gemini-4-neon-high".to_owned(),
            account: None,
        };
        let (inst, m, options) = from_choice(&choice, &acps).unwrap();
        assert_eq!((inst.id.as_str(), m.id.as_str()), ("dsh", "gemini-4-neon"));
        assert_eq!(options, [val("effort", "high")]);
    }
}
