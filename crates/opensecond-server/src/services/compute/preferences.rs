//! Owner-synced provider/model UI preferences (`GET`/`PUT /api/providers/preferences`) and
//! compatibility preference updates for `routes/picker.rs`.

use std::collections::BTreeMap;

use opensecond_api::providers::AccessMode;
use opensecond_api::providers::picker::{
    ModelKey, ModelSelection, OptionValue, ProviderPreferences,
};
use opensecond_core::RoomId;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{ComputeTarget, CostClass, DriverKind as ComputeDriverKind};
use opensecond_core::providers::RuntimeMode;
use opensecond_db::{SettingKey, SettingStore};
use serde::de::DeserializeOwned;

use super::{ComputeError, ComputeService};
use crate::services::providers::SERVER_DEVICE;

/// The most favourites the owner keeps.
pub const MAX_FAVORITES: usize = 32;

/// The most hidden models the owner keeps.
pub const MAX_HIDDEN_MODELS: usize = 128;

/// The owner's favourite models in the composer's picker.
pub const PICKER_FAVORITES: SettingKey<Vec<ModelKey>> = SettingKey::new("pickerFavorites");

/// Legacy hyphenated key for [`PICKER_FAVORITES`] (read fallback only).
pub const LEGACY_PICKER_FAVORITES: SettingKey<Vec<ModelKey>> = SettingKey::new("picker-favorites");

/// Per-instance custom model ordering in the composer's picker.
pub const PICKER_MODEL_ORDER: SettingKey<BTreeMap<String, Vec<String>>> =
    SettingKey::new("pickerModelOrder");

/// Legacy hyphenated key for [`PICKER_MODEL_ORDER`] (read fallback only).
pub const LEGACY_PICKER_MODEL_ORDER: SettingKey<BTreeMap<String, Vec<String>>> =
    SettingKey::new("picker-model-order");

/// Models hidden from the composer's picker.
pub const PICKER_HIDDEN_MODELS: SettingKey<Vec<ModelKey>> = SettingKey::new("pickerHiddenModels");

/// Legacy hyphenated key for [`PICKER_HIDDEN_MODELS`] (read fallback only).
pub const LEGACY_PICKER_HIDDEN_MODELS: SettingKey<Vec<ModelKey>> =
    SettingKey::new("picker-hidden-models");

impl ComputeService {
    /// Reads synced owner preferences across Desktop and Mobile (`GET /api/providers/preferences`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Database`] when reading preferences or compute bindings fails.
    pub async fn preferences(&self) -> Result<ProviderPreferences, ComputeError> {
        let settings = self.parts.db.settings();
        let default_chat = match self.get_agent_brain(AgentId::MAIN.as_str()).await {
            Ok(brain) => brain
                .primary
                .map(|t| selection_from_target_dto(&t, brain.mode)),
            Err(ComputeError::Database(db)) => return Err(ComputeError::Database(db)),
            Err(_) => None,
        };
        let default_tasks = match self.personal_coding_primary().await {
            Ok(target) => target.map(|t| selection_from_core_target(&t, None)),
            Err(ComputeError::Database(db)) => return Err(ComputeError::Database(db)),
            Err(_) => None,
        };
        Ok(ProviderPreferences {
            favorites: read_setting(&settings, &PICKER_FAVORITES, &LEGACY_PICKER_FAVORITES).await,
            model_order: read_setting(&settings, &PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER)
                .await,
            hidden_models: read_setting(
                &settings,
                &PICKER_HIDDEN_MODELS,
                &LEGACY_PICKER_HIDDEN_MODELS,
            )
            .await,
            default_chat,
            default_tasks,
        })
    }

    /// Saves synced owner preferences (`PUT /api/providers/preferences`).
    ///
    /// # Errors
    ///
    /// [`ComputeError::Invalid`] when bounds are exceeded; [`ComputeError::Database`] on storage
    /// failure.
    pub async fn save_preferences(
        &self,
        prefs: &ProviderPreferences,
    ) -> Result<ProviderPreferences, ComputeError> {
        self.update_ui_preferences(
            Some(&prefs.favorites),
            Some(&prefs.model_order),
            Some(&prefs.hidden_models),
        )
        .await?;
        if let Some(chat) = &prefs.default_chat {
            let options = options_to_map(&chat.options);
            let mode = chat
                .mode
                .as_ref()
                .and_then(|m| RuntimeMode::parse(m.as_str()));
            let target = self
                .resolve_or_synthesize_target(&chat.instance_id, None, &chat.model, options.clone())
                .await?;
            self.set_room_chat_target(RoomId::MAIN, target, options, mode)
                .await?;
        } else {
            let current = self.get_agent_brain(AgentId::MAIN.as_str()).await.ok();
            let write = opensecond_api::compute::AgentBrainWrite {
                primary: None,
                policy_id: current.as_ref().and_then(|b| b.policy_id.clone()),
                options: current.as_ref().map_or_default(|b| b.options.clone()),
                mode: current.and_then(|b| b.mode),
                ..Default::default()
            };
            self.set_agent_brain(AgentId::MAIN.as_str(), &write).await?;
        }

        if let Some(tasks) = &prefs.default_tasks {
            let options = options_to_map(&tasks.options);
            let target = self
                .resolve_or_synthesize_target(&tasks.instance_id, None, &tasks.model, options)
                .await?;
            self.set_personal_coding_default(Some(target)).await?;
        } else {
            self.set_personal_coding_default(None).await?;
        }
        self.preferences().await
    }

    /// Reads the raw owner UI preferences (`favorites`, `model_order`, `hidden_models`).
    pub(crate) async fn ui_preferences(
        &self,
    ) -> (Vec<ModelKey>, BTreeMap<String, Vec<String>>, Vec<ModelKey>) {
        let settings = self.parts.db.settings();
        (
            read_setting(&settings, &PICKER_FAVORITES, &LEGACY_PICKER_FAVORITES).await,
            read_setting(&settings, &PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER).await,
            read_setting(
                &settings,
                &PICKER_HIDDEN_MODELS,
                &LEGACY_PICKER_HIDDEN_MODELS,
            )
            .await,
        )
    }

    /// Updates only the supplied owner UI preference keys without modifying default chat/task
    /// compute bindings.
    ///
    /// # Errors
    ///
    /// [`ComputeError::Invalid`] when list bounds are exceeded; [`ComputeError::Database`] on
    /// storage failure.
    pub(crate) async fn update_ui_preferences(
        &self,
        favorites: Option<&[ModelKey]>,
        model_order: Option<&BTreeMap<String, Vec<String>>>,
        hidden_models: Option<&[ModelKey]>,
    ) -> Result<(), ComputeError> {
        let settings = self.parts.db.settings();
        if let Some(favorites) = favorites {
            write_favorites(&settings, favorites).await?;
        }
        if let Some(model_order) = model_order {
            write_model_order(&settings, model_order).await?;
        }
        if let Some(hidden_models) = hidden_models {
            write_hidden_models(&settings, hidden_models).await?;
        }
        Ok(())
    }

    async fn resolve_or_synthesize_target(
        &self,
        instance_id: &str,
        device: Option<&str>,
        model: &str,
        options: BTreeMap<String, String>,
    ) -> Result<ComputeTarget, ComputeError> {
        if let Some(target) = self
            .target_from_picker_selection(instance_id, device, model, options.clone())
            .await?
        {
            return Ok(target);
        }
        let trimmed = model.trim();
        let driver =
            if instance_id == "acp" || crate::services::providers::runs_on_acp(trimmed, &[]) {
                ComputeDriverKind::Acp
            } else if trimmed.starts_with("gpt") || trimmed.starts_with('o') {
                ComputeDriverKind::Codex
            } else if trimmed.contains('/') {
                ComputeDriverKind::OpenCode
            } else {
                ComputeDriverKind::Claude
            };
        let family = match driver {
            ComputeDriverKind::Claude | ComputeDriverKind::Http => "claude".to_owned(),
            ComputeDriverKind::Codex => "codex:~/.codex".to_owned(),
            ComputeDriverKind::OpenCode => "opencode:local".to_owned(),
            ComputeDriverKind::Acp => format!("acp:{}", instance_id.trim()),
        };
        Ok(ComputeTarget {
            device: device.unwrap_or(SERVER_DEVICE).to_owned(),
            instance_id: instance_id.trim().to_owned(),
            driver,
            continuation_family: family,
            model: trimmed.to_owned(),
            options,
            cost_class: CostClass::IncludedQuota,
            supports_native_swarm: matches!(driver, ComputeDriverKind::Claude),
            supports_guarded_gate: true,
        })
    }
}

async fn write_favorites(
    settings: &SettingStore,
    favorites: &[ModelKey],
) -> Result<(), ComputeError> {
    if favorites.len() > MAX_FAVORITES {
        return Err(ComputeError::Invalid(format!(
            "At most {MAX_FAVORITES} favourites."
        )));
    }
    let mut kept: Vec<ModelKey> = Vec::new();
    for favorite in favorites {
        if !kept.contains(favorite) {
            kept.push(favorite.clone());
        }
    }
    settings
        .set_clearing_legacy(&PICKER_FAVORITES, &LEGACY_PICKER_FAVORITES, &kept)
        .await?;
    Ok(())
}

async fn write_model_order(
    settings: &SettingStore,
    model_order: &BTreeMap<String, Vec<String>>,
) -> Result<(), ComputeError> {
    let mut cleaned: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (instance_id, ids) in model_order {
        let key = instance_id.trim();
        if key.is_empty() {
            continue;
        }
        let mut list: Vec<String> = Vec::new();
        for id in ids {
            let trimmed = id.trim();
            if !trimmed.is_empty() && !list.iter().any(|existing| existing == trimmed) {
                list.push(trimmed.to_owned());
            }
        }
        if !list.is_empty() {
            cleaned.insert(key.to_owned(), list);
        }
    }
    if cleaned.is_empty() {
        let _ = settings
            .remove_with_legacy(&PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER)
            .await?;
    } else {
        settings
            .set_clearing_legacy(&PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER, &cleaned)
            .await?;
    }
    Ok(())
}

async fn write_hidden_models(
    settings: &SettingStore,
    hidden_models: &[ModelKey],
) -> Result<(), ComputeError> {
    if hidden_models.len() > MAX_HIDDEN_MODELS {
        return Err(ComputeError::Invalid(format!(
            "At most {MAX_HIDDEN_MODELS} hidden models."
        )));
    }
    let mut kept: Vec<ModelKey> = Vec::new();
    for item in hidden_models {
        if !kept.contains(item) {
            kept.push(item.clone());
        }
    }
    if kept.is_empty() {
        let _ = settings
            .remove_with_legacy(&PICKER_HIDDEN_MODELS, &LEGACY_PICKER_HIDDEN_MODELS)
            .await?;
    } else {
        settings
            .set_clearing_legacy(&PICKER_HIDDEN_MODELS, &LEGACY_PICKER_HIDDEN_MODELS, &kept)
            .await?;
    }
    Ok(())
}

async fn read_setting<T: Default + DeserializeOwned>(
    settings: &SettingStore,
    key: &SettingKey<T>,
    legacy: &SettingKey<T>,
) -> T {
    match settings.get_with_fallback(key, legacy).await {
        Ok(Some(value)) => value,
        Ok(None) => T::default(),
        Err(error) => {
            tracing::warn!(%error, key = key.name(), "setting could not be read");
            T::default()
        }
    }
}

fn options_to_map(options: &[OptionValue]) -> BTreeMap<String, String> {
    options
        .iter()
        .filter(|o| !o.id.trim().is_empty() && !o.value.trim().is_empty())
        .map(|o| (o.id.trim().to_owned(), o.value.trim().to_owned()))
        .collect()
}

fn selection_from_core_target(target: &ComputeTarget, mode: Option<RuntimeMode>) -> ModelSelection {
    let options = target
        .options
        .iter()
        .map(|(id, value)| OptionValue {
            id: id.clone(),
            value: value.clone(),
        })
        .collect();
    ModelSelection {
        instance_id: target.instance_id.clone(),
        model: target.model.clone(),
        options,
        mode: mode.map(|m| AccessMode::from(m.word())),
    }
}

fn selection_from_target_dto(
    target: &opensecond_api::compute::ComputeTargetDto,
    mode: Option<AccessMode>,
) -> ModelSelection {
    let options = target
        .options
        .iter()
        .map(|(id, value)| OptionValue {
            id: id.clone(),
            value: value.clone(),
        })
        .collect();
    ModelSelection {
        instance_id: target.instance_id.clone(),
        model: target.model.clone(),
        options,
        mode,
    }
}
