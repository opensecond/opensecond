//! Compatibility facade over [`ComputeService`] for
//! `GET`/`PUT /api/rooms/{id}/picker` and `GET`/`PUT /api/providers/preferences`: lists every
//! enabled provider instance with its models, options, and access modes, keeps the owner's
//! UI preferences (`Favorites`, `ModelOrder`, `HiddenModels`), and delegates active target
//! selection and default chat/task policies to `ComputeService`.

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock, Weak};

use opensecond_api::providers::picker::{
    ModeChoice, ModelKey, ModelOptionSpec, ModelSelection, OptionKind, OptionRole, OptionValue,
    PickerChange, PickerInstance, PickerModel, PickerPage, ProviderPreferences,
};
use opensecond_api::providers::{
    AccessMode, Choice, ConfigValue, ProviderAuth, ProviderInstance, ProviderSource,
};
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{ComputeTarget, DriverKind as ComputeDriverKind};
use opensecond_core::failover::FailoverEvent;
use opensecond_core::providers::continuation::ContinuationOutcome;
use opensecond_core::providers::models::{self, ModelDescriptor, OptionDescriptor};
use opensecond_core::providers::{DriverKind, ModePolicy, ModeScope, RuntimeMode, descriptor};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, LEGACY_MODE_POLICY, MODE_POLICY, RoomStore, SettingKey, SettingStore,
};
use serde::de::DeserializeOwned;

use crate::services::claude::KeptSession;
use crate::services::compute::{ComputeError, ComputeService};
use crate::services::ember_model::{EmberModels, ModelChoice, ModelError, Provider};
use crate::services::pools::{PoolService, SERVER_CLAUDE_POOL_ID};
use crate::services::providers::{ProviderService, SERVER_DEVICE};
use crate::services::room_context::RoomContextService;
use crate::services::runners::RunnerService;
use crate::services::talk::Assistant;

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

/// The owner's ceilings, as kept in `settings` ([`ModePolicy::default`] when none is kept, or it
/// can't be read).
pub async fn policy(settings: &SettingStore) -> ModePolicy {
    match settings
        .get_with_fallback(&MODE_POLICY, &LEGACY_MODE_POLICY)
        .await
    {
        Ok(Some(policy)) => policy,
        Ok(None) => ModePolicy::default(),
        Err(error) => {
            tracing::warn!(%error, "the mode ceilings could not be read");
            ModePolicy::default()
        }
    }
}

/// Why a picker change was refused.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PickerError {
    /// No room has that id.
    #[error("No such room.")]
    NoRoom,
    /// The change breaks a rule, in words.
    #[error("{0}")]
    Invalid(String),
    /// The database failed.
    #[error("database error")]
    Database(#[from] DbError),
}

impl From<ModelError> for PickerError {
    fn from(error: ModelError) -> Self {
        match error {
            ModelError::NoRoom => Self::NoRoom,
            ModelError::Database(error) => Self::Database(error),
            other => Self::Invalid(format!("{other}.")),
        }
    }
}

/// What [`PickerService`] is built from.
#[derive(Clone, Debug)]
pub struct PickerParts {
    /// Every device's provider instances.
    pub providers: ProviderService,
    /// The ember's models: the Claude catalog and each room's choice.
    pub models: EmberModels,
    /// The runners, and the models each one's ACP agent said it has.
    pub runners: RunnerService,
    /// Favourites, model order, hidden models, owner ceilings, and agent session metadata.
    pub settings: SettingStore,
    /// The rooms.
    pub rooms: RoomStore,
    /// Failover pools and failover history.
    pub pools: PoolService,
    /// Room context window tracker.
    pub room_context: RoomContextService,
    /// Runtime assistant for resetting active in-memory room sessions.
    pub assistant: Weak<dyn Assistant>,
    /// Clock for timestamps on manual reset history events.
    pub clock: Arc<dyn Clock>,
}

/// The picker of every room (delegating runtime compute selections to [`ComputeService`]).
#[derive(Clone, Debug)]
pub struct PickerService {
    parts: Arc<PickerParts>,
    compute: Arc<OnceLock<ComputeService>>,
}

/// An instance in the rail with what its checks need.
#[derive(Debug)]
struct Offer {
    instance: PickerInstance,
    driver: DriverKind,
    models: Vec<ModelDescriptor>,
    /// An ACP instance's model ids as its agent takes them (levels not folded).
    ids: Vec<String>,
    driver_modes: Vec<RuntimeMode>,
    instance_modes: Vec<RuntimeMode>,
}

impl Offer {
    fn model(&self, id: &str) -> Option<&ModelDescriptor> {
        self.models.iter().find(|m| m.id == id)
    }
}

impl PickerService {
    /// The picker over `parts`.
    #[must_use]
    pub fn new(parts: PickerParts) -> Self {
        Self {
            parts: Arc::new(parts),
            compute: Arc::default(),
        }
    }

    /// Attaches [`ComputeService`] so room/default selections read and persist through the
    /// authoritative compute layer.
    pub fn use_compute(&self, compute: ComputeService) {
        drop(self.compute.set(compute));
    }

    /// `room`'s picker.
    ///
    /// # Errors
    ///
    /// [`PickerError::NoRoom`]; [`PickerError::Database`].
    pub async fn page(&self, room: RoomId) -> Result<PickerPage, PickerError> {
        self.room(room).await?;
        let policy = policy(&self.parts.settings).await;
        let offers = self.offers(&policy).await?;
        self.page_of(room, &offers, &policy).await
    }

    /// Makes `change` to `room`'s picker and answers with the page. Honors `favorites`,
    /// `model_order`, `hidden_models`, `selection`, and `start_afresh`.
    ///
    /// # Errors
    ///
    /// [`PickerError::Invalid`] for an instance or model the room can't run on, an unknown
    /// mode, or oversized lists; [`PickerError::NoRoom`]; [`PickerError::Database`].
    pub async fn change(
        &self,
        room: RoomId,
        change: &PickerChange,
    ) -> Result<PickerPage, PickerError> {
        self.room(room).await?;
        if let Some(favorites) = &change.favorites {
            self.write_favorites(favorites).await?;
        }
        if let Some(model_order) = &change.model_order {
            self.write_model_order(model_order).await?;
        }
        if let Some(hidden_models) = &change.hidden_models {
            self.write_hidden_models(hidden_models).await?;
        }
        let policy = policy(&self.parts.settings).await;
        let offers = self.offers(&policy).await?;
        if let Some(asked) = &change.selection {
            self.select(room, asked, &offers, &policy).await?;
        }
        if change.start_afresh {
            self.start_afresh(room).await?;
        }
        self.page_of(room, &offers, &policy).await
    }

    /// Reads synced owner preferences across Desktop and Mobile (`GET /api/providers/preferences`).
    ///
    /// # Errors
    ///
    /// [`PickerError::Database`] when reading preferences fails.
    pub async fn preferences(&self) -> Result<ProviderPreferences, PickerError> {
        let (default_chat, default_tasks) = match self.compute.get() {
            Some(compute) => {
                let chat = match compute.get_agent_brain(AgentId::MAIN.as_str()).await {
                    Ok(brain) => brain
                        .primary
                        .map(|t| selection_from_target_dto(&t, brain.mode)),
                    Err(ComputeError::Database(db)) => return Err(PickerError::Database(db)),
                    Err(_) => None,
                };
                let tasks = match compute.personal_coding_primary().await {
                    Ok(target) => target.map(|t| selection_from_core_target(&t, None)),
                    Err(ComputeError::Database(db)) => return Err(PickerError::Database(db)),
                    Err(_) => None,
                };
                (chat, tasks)
            }
            None => (None, None),
        };
        Ok(ProviderPreferences {
            favorites: read_setting(
                &self.parts.settings,
                &PICKER_FAVORITES,
                &LEGACY_PICKER_FAVORITES,
            )
            .await,
            model_order: read_setting(
                &self.parts.settings,
                &PICKER_MODEL_ORDER,
                &LEGACY_PICKER_MODEL_ORDER,
            )
            .await,
            hidden_models: read_setting(
                &self.parts.settings,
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
    /// [`PickerError::Invalid`] when bounds are exceeded; [`PickerError::Database`] on storage
    /// failure.
    pub async fn save_preferences(
        &self,
        prefs: &ProviderPreferences,
    ) -> Result<ProviderPreferences, PickerError> {
        self.write_favorites(&prefs.favorites).await?;
        self.write_model_order(&prefs.model_order).await?;
        self.write_hidden_models(&prefs.hidden_models).await?;
        if let Some(compute) = self.compute.get() {
            if let Some(chat) = &prefs.default_chat {
                let options = options_to_map(&chat.options);
                let mode = chat
                    .mode
                    .as_ref()
                    .and_then(|m| RuntimeMode::parse(m.as_str()));
                let target = resolve_or_synthesize_target(
                    compute,
                    &chat.instance_id,
                    None,
                    &chat.model,
                    options.clone(),
                )
                .await?;
                compute
                    .set_room_chat_target(RoomId::MAIN, target, options, mode)
                    .await
                    .map_err(compute_err)?;
            } else {
                let current = compute.get_agent_brain(AgentId::MAIN.as_str()).await.ok();
                let write = opensecond_api::compute::AgentBrainWrite {
                    primary: None,
                    policy_id: current.as_ref().and_then(|b| b.policy_id.clone()),
                    options: current.as_ref().map_or_default(|b| b.options.clone()),
                    mode: current.and_then(|b| b.mode),
                    ..Default::default()
                };
                if let Err(err) = compute
                    .set_agent_brain(AgentId::MAIN.as_str(), &write)
                    .await
                {
                    match err {
                        ComputeError::Database(db) => return Err(PickerError::Database(db)),
                        other => return Err(PickerError::Invalid(other.to_string())),
                    }
                }
            }

            if let Some(tasks) = &prefs.default_tasks {
                let options = options_to_map(&tasks.options);
                let target = resolve_or_synthesize_target(
                    compute,
                    &tasks.instance_id,
                    None,
                    &tasks.model,
                    options,
                )
                .await?;
                compute
                    .set_personal_coding_default(Some(target))
                    .await
                    .map_err(compute_err)?;
            } else {
                compute
                    .set_personal_coding_default(None)
                    .await
                    .map_err(compute_err)?;
            }
        }
        self.preferences().await
    }

    /// Unified manual "Start afresh" for `room`: clears `agentSession:<room>`, clears
    /// `room_context` and emits `RoomContextEvent { context: None }`, drops any cached runtime
    /// session, and records [`ContinuationOutcome::ManualReset`].
    ///
    /// # Errors
    ///
    /// [`PickerError::Database`] when persisting state or failover history fails.
    pub async fn start_afresh(&self, room: RoomId) -> Result<(), PickerError> {
        let kept: Option<KeptSession> = self
            .parts
            .settings
            .get(&opensecond_db::agent_session_key(room))
            .await?;
        let resolved = match self.compute.get() {
            Some(compute) => compute.resolve_room_chat(room).await.ok().flatten(),
            None => None,
        };

        crate::services::continuation::clear_room_session_and_context(
            room,
            &self.parts.settings,
            Some(&self.parts.room_context),
        )
        .await?;
        if let Some(assistant) = self.parts.assistant.upgrade() {
            assistant.reset_room_session(room);
        }

        let driver = resolved.as_ref().map_or(DriverKind::Claude, |r| {
            opensecond_core::compute::compute_to_driver(r.decision.selected.driver)
        });
        let device = kept
            .as_ref()
            .and_then(|k| k.machine.clone())
            .or_else(|| {
                resolved
                    .as_ref()
                    .map(|r| r.decision.selected.device.clone())
            })
            .unwrap_or_else(|| SERVER_DEVICE.to_owned());
        let from_instance = kept
            .as_ref()
            .and_then(|k| k.account.clone())
            .or_else(|| {
                resolved
                    .as_ref()
                    .map(|r| r.decision.selected.instance_id.clone())
            })
            .unwrap_or_else(|| "default".to_owned());
        let (pool_id, continuation_family) = self
            .parts
            .pools
            .pool_for_member(&device, &from_instance)
            .await
            .unwrap_or_else(|| {
                let pool = if device == SERVER_DEVICE && driver == DriverKind::Claude {
                    SERVER_CLAUDE_POOL_ID.to_owned()
                } else {
                    "manual".to_owned()
                };
                let family = match &driver {
                    DriverKind::Claude | DriverKind::Http => "claude".to_owned(),
                    DriverKind::Codex => "codex:~/.codex".to_owned(),
                    DriverKind::OpenCode => "opencode:local".to_owned(),
                    DriverKind::Acp => format!("acp:{from_instance}"),
                    DriverKind::Other(w) => format!("{w}:{from_instance}"),
                };
                (pool, family)
            });

        self.parts
            .pools
            .record_failover(FailoverEvent {
                id: 0,
                at: self.parts.clock.now(),
                pool_id,
                continuation_family,
                driver,
                device,
                room_id: Some(room),
                session_id: kept.and_then(|k| k.id),
                from_instance,
                to_instance: None,
                reason: "manual start afresh".to_owned(),
                outcome: ContinuationOutcome::ManualReset,
                detail: None,
                resume_at: None,
            })
            .await?;
        Ok(())
    }

    async fn write_favorites(&self, favorites: &[ModelKey]) -> Result<(), PickerError> {
        if favorites.len() > MAX_FAVORITES {
            return Err(PickerError::Invalid(format!(
                "At most {MAX_FAVORITES} favourites."
            )));
        }
        let mut kept: Vec<ModelKey> = Vec::new();
        for favorite in favorites {
            if !kept.contains(favorite) {
                kept.push(favorite.clone());
            }
        }
        self.parts
            .settings
            .set_clearing_legacy(&PICKER_FAVORITES, &LEGACY_PICKER_FAVORITES, &kept)
            .await?;
        Ok(())
    }

    async fn write_model_order(
        &self,
        model_order: &BTreeMap<String, Vec<String>>,
    ) -> Result<(), PickerError> {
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
            let _ = self
                .parts
                .settings
                .remove_with_legacy(&PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER)
                .await?;
        } else {
            self.parts
                .settings
                .set_clearing_legacy(&PICKER_MODEL_ORDER, &LEGACY_PICKER_MODEL_ORDER, &cleaned)
                .await?;
        }
        Ok(())
    }

    async fn write_hidden_models(&self, hidden_models: &[ModelKey]) -> Result<(), PickerError> {
        if hidden_models.len() > MAX_HIDDEN_MODELS {
            return Err(PickerError::Invalid(format!(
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
            let _ = self
                .parts
                .settings
                .remove_with_legacy(&PICKER_HIDDEN_MODELS, &LEGACY_PICKER_HIDDEN_MODELS)
                .await?;
        } else {
            self.parts
                .settings
                .set_clearing_legacy(&PICKER_HIDDEN_MODELS, &LEGACY_PICKER_HIDDEN_MODELS, &kept)
                .await?;
        }
        Ok(())
    }

    /// Checks that `room` is a room.
    async fn room(&self, room: RoomId) -> Result<(), PickerError> {
        if self
            .parts
            .rooms
            .list()
            .await?
            .iter()
            .any(|known| known.id == room)
        {
            Ok(())
        } else {
            Err(PickerError::NoRoom)
        }
    }

    /// Keeps `asked`, checked and clamped, as `room`'s pick and model choice.
    async fn select(
        &self,
        room: RoomId,
        asked: &ModelSelection,
        offers: &[Offer],
        policy: &ModePolicy,
    ) -> Result<(), PickerError> {
        let offer = offers
            .iter()
            .find(|o| o.instance.id == asked.instance_id)
            .ok_or_else(|| {
                PickerError::Invalid(format!(
                    "No enabled provider {} can run this room.",
                    asked.instance_id
                ))
            })?;
        let model = offer.model(&asked.model).ok_or_else(|| {
            PickerError::Invalid(format!(
                "{} is not a model of {}.",
                asked.model, offer.instance.label
            ))
        })?;
        let mode = match &asked.mode {
            Some(word) => Some(RuntimeMode::parse(word.as_str()).ok_or_else(|| {
                PickerError::Invalid(format!("{} is not an access mode.", word.as_str()))
            })?),
            None => None,
        };
        let selection = clamped(offer, model, &asked.options, mode, *policy);
        let options_map = options_to_map(&selection.options);
        let effort = selection
            .options
            .iter()
            .find(|o| o.id == models::REASONING)
            .map(|o| o.value.as_str());
        let (provider, applied, account) = match offer.driver {
            DriverKind::Acp => (
                Provider::Gemini,
                models::acp_model_at(&model.id, effort, &offer.ids),
                None,
            ),
            DriverKind::Claude | DriverKind::Http | DriverKind::Codex | DriverKind::OpenCode => (
                Provider::Claude,
                model.id.clone(),
                Some(offer.instance.id.clone()),
            ),
            DriverKind::Other(_) => {
                return Err(PickerError::Invalid(format!(
                    "{} can't run a room yet.",
                    offer.instance.label
                )));
            }
        };
        let before = self.parts.models.of(room).await?.map(|(c, _)| c);
        if let Some(compute) = self.compute.get() {
            let core_driver = opensecond_core::compute::driver_to_compute(&offer.driver);
            let target = compute
                .target_from_picker_selection(
                    &offer.instance.id,
                    Some(&offer.instance.device),
                    &applied,
                    options_map.clone(),
                )
                .await
                .map_err(compute_err)?
                .unwrap_or_else(|| {
                    synthesized_target(
                        &offer.instance.device,
                        &offer.instance.id,
                        core_driver,
                        &applied,
                        options_map.clone(),
                    )
                });
            let clamped_mode = selection
                .mode
                .as_ref()
                .and_then(|m| RuntimeMode::parse(m.as_str()));
            compute
                .set_room_chat_target(room, target, options_map, clamped_mode)
                .await
                .map_err(compute_err)?;
        }
        let next_choice = ModelChoice {
            provider,
            model: applied,
            account,
        };
        self.parts
            .models
            .announce_transition(room, before.as_ref(), &next_choice)
            .await?;
        Ok(())
    }

    /// The page of `room` over `offers`.
    async fn page_of(
        &self,
        room: RoomId,
        offers: &[Offer],
        policy: &ModePolicy,
    ) -> Result<PickerPage, PickerError> {
        let model_order: BTreeMap<String, Vec<String>> = read_setting(
            &self.parts.settings,
            &PICKER_MODEL_ORDER,
            &LEGACY_PICKER_MODEL_ORDER,
        )
        .await;
        let hidden_models: Vec<ModelKey> = read_setting(
            &self.parts.settings,
            &PICKER_HIDDEN_MODELS,
            &LEGACY_PICKER_HIDDEN_MODELS,
        )
        .await;
        let instances: Vec<PickerInstance> = offers
            .iter()
            .map(|o| apply_visibility_and_order(&o.instance, &model_order, &hidden_models))
            .collect();
        let pools = self.parts.pools.picker_pools().await?;
        Ok(PickerPage {
            instances,
            pools,
            favorites: self.favorites(offers).await,
            model_order,
            hidden_models,
            selection: self.selection(room, offers, policy).await?,
            ceiling: AccessMode::from(policy.rooms.word()),
        })
    }

    /// The owner's favourites that name an instance and model in `offers`.
    async fn favorites(&self, offers: &[Offer]) -> Vec<ModelKey> {
        let kept: Vec<ModelKey> = match self
            .parts
            .settings
            .get_with_fallback(&PICKER_FAVORITES, &LEGACY_PICKER_FAVORITES)
            .await
        {
            Ok(Some(items)) => items,
            Ok(None) => Vec::new(),
            Err(error) => {
                tracing::warn!(%error, "the favourite models could not be read");
                Vec::new()
            }
        };
        let mut out: Vec<ModelKey> = Vec::new();
        for favorite in kept {
            let known = offers.iter().any(|o| {
                o.instance.id == favorite.instance_id && o.model(&favorite.model).is_some()
            });
            if known && !out.contains(&favorite) && out.len() < MAX_FAVORITES {
                out.push(favorite);
            }
        }
        out
    }

    /// What `room` runs on now: its pick while its model choice is still the one the pick set,
    /// else its model choice on the instance that runs it; clamped either way.
    async fn selection(
        &self,
        room: RoomId,
        offers: &[Offer],
        policy: &ModePolicy,
    ) -> Result<Option<ModelSelection>, PickerError> {
        if let Some(compute) = self.compute.get()
            && let Ok(Some(resolved)) = compute.resolve_room_chat(room).await
        {
            let target = &resolved.decision.selected;
            if let Some(offer) = offers
                .iter()
                .find(|o| o.instance.id == target.instance_id && o.instance.device == target.device)
                .or_else(|| offers.iter().find(|o| o.instance.id == target.instance_id))
            {
                let mut opts: Vec<OptionValue> = resolved
                    .options
                    .iter()
                    .map(|(id, value)| OptionValue {
                        id: id.clone(),
                        value: value.clone(),
                    })
                    .collect();
                let matched = offer
                    .model(&target.model)
                    .map(|m| (m, None))
                    .or_else(|| {
                        offer.models.iter().find_map(|m| {
                            let level = target.model.strip_prefix(&m.id)?.strip_prefix('-')?;
                            let takes = m
                                .options
                                .iter()
                                .any(|opt| opt.id() == models::REASONING && opt.takes(level));
                            takes.then_some((m, Some(level.to_owned())))
                        })
                    })
                    .or_else(|| {
                        (!resolved.has_own_target).then(|| {
                            offer
                                .models
                                .iter()
                                .find(|m| m.is_default)
                                .or_else(|| offer.models.first())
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
                    return Ok(Some(clamped(offer, model, &opts, resolved.mode, *policy)));
                }
            }
        }
        let current = self.parts.models.of(room).await?.map(|(choice, _)| choice);
        let Some(current) = current else {
            return Ok(None);
        };
        Ok(from_choice(&current, offers)
            .map(|(offer, model, options)| clamped(offer, model, &options, None, *policy)))
    }

    /// The rail: every enabled instance of every device, in the providers page's order.
    async fn offers(&self, policy: &ModePolicy) -> Result<Vec<Offer>, PickerError> {
        let page = self.parts.providers.page_cached().await;
        let default = self.parts.models.default().await?;
        let mut claude: Vec<String> = self
            .parts
            .models
            .options()
            .into_iter()
            .filter(|option| option.provider == Provider::Claude)
            .map(|option| option.model)
            .collect();
        if let Some(default) = default.filter(|d| d.provider == Provider::Claude)
            && let Some(at) = claude.iter().position(|m| *m == default.model)
        {
            let first = claude.remove(at);
            claude.insert(0, first);
        }
        Ok(page
            .instances
            .into_iter()
            .filter(|instance| instance.enabled)
            .map(|instance| self.offer(instance, &claude, *policy))
            .collect())
    }

    /// One instance in the rail, its models from `claude` (the catalog's, default first) or its
    /// ACP agent's.
    fn offer(&self, instance: ProviderInstance, claude: &[String], policy: ModePolicy) -> Offer {
        let driver = DriverKind::from(instance.driver.as_str());
        let mut ids: Vec<String> = Vec::new();
        let models: Vec<ModelDescriptor> = match driver {
            DriverKind::Claude | DriverKind::Http => claude
                .iter()
                .enumerate()
                .map(|(at, id)| models::describe(&driver, id, &[], at == 0))
                .collect(),
            DriverKind::Acp => {
                if let Some(ConfigValue::List(listed)) = instance.config.get("models") {
                    ids.extend(listed.iter().cloned());
                }
                for seen in self.parts.runners.engines(&instance.device).acp_models {
                    if !ids.contains(&seen) {
                        ids.push(seen);
                    }
                }
                models::acp_models(&ids)
                    .iter()
                    .enumerate()
                    .map(|(at, (id, levels))| models::describe(&driver, id, levels, at == 0))
                    .collect()
            }
            DriverKind::Codex => {
                configured_or_default_models(&instance, &driver, CODEX_DEFAULT_MODELS)
            }
            DriverKind::OpenCode => {
                configured_or_default_models(&instance, &driver, OPENCODE_DEFAULT_MODELS)
            }
            DriverKind::Other(_) => Vec::new(),
        };
        let driver_modes: Vec<RuntimeMode> =
            descriptor(&driver).map_or_else(Vec::new, |d| d.modes.to_vec());
        let instance_modes: Vec<RuntimeMode> = instance
            .modes
            .iter()
            .filter_map(|m| RuntimeMode::parse(m.as_str()))
            .collect();
        let mode_choices = driver_modes
            .iter()
            .map(|&mode| {
                let refused = policy
                    .check(ModeScope::Room, mode, &driver_modes, &instance_modes)
                    .err();
                ModeChoice {
                    mode: AccessMode::from(mode.word()),
                    label: mode.label().to_owned(),
                    allowed: refused.is_none(),
                    reason: refused.map(|why| why.to_string()),
                }
            })
            .collect();
        let why = self.why_unavailable(&instance, &driver, models.is_empty());
        let picker = PickerInstance {
            id: instance.id,
            driver: instance.driver,
            device: instance.device,
            label: instance.label,
            initials: instance.initials,
            accent: instance.accent,
            auth: instance.health.auth.clone(),
            available: why.is_none(),
            why,
            models: models.iter().map(model_to_wire).collect(),
            modes: mode_choices,
        };
        Offer {
            instance: picker,
            driver,
            models,
            ids,
            driver_modes,
            instance_modes,
        }
    }

    /// Why a room can't run on `instance` now, if it can't.
    fn why_unavailable(
        &self,
        instance: &ProviderInstance,
        driver: &DriverKind,
        no_models: bool,
    ) -> Option<String> {
        let health = &instance.health;
        if health.checked_at.is_some() && !health.installed {
            return Some(
                health
                    .error
                    .clone()
                    .unwrap_or_else(|| format!("It isn't installed on {}.", instance.device)),
            );
        }
        if health.auth == ProviderAuth::Unauthenticated {
            return Some(health.auth_detail.as_ref().map_or_else(
                || "It isn't signed in.".to_owned(),
                |detail| format!("It isn't signed in: {detail}"),
            ));
        }
        if no_models {
            return Some("It offers no models yet.".to_owned());
        }
        if instance.source == ProviderSource::Server && driver.is_account() {
            return self.parts.models.why_down(Provider::Claude);
        }
        None
    }
}

/// The instance and model that run `choice` (a room's model choice), with the options its model
/// id carries (an ACP level).
fn from_choice<'a>(
    choice: &ModelChoice,
    offers: &'a [Offer],
) -> Option<(&'a Offer, &'a ModelDescriptor, Vec<OptionValue>)> {
    match choice.provider {
        Provider::Gemini => offers
            .iter()
            .filter(|o| o.driver == DriverKind::Acp)
            .find_map(|o| {
                o.models.iter().find_map(|m| {
                    if m.id == choice.model {
                        return Some((o, m, Vec::new()));
                    }
                    let level = choice.model.strip_prefix(&m.id)?.strip_prefix('-')?;
                    let takes = m
                        .options
                        .iter()
                        .any(|opt| opt.id() == models::REASONING && opt.takes(level));
                    takes.then(|| {
                        (
                            o,
                            m,
                            vec![OptionValue {
                                id: models::REASONING.to_owned(),
                                value: level.to_owned(),
                            }],
                        )
                    })
                })
            }),
        Provider::Claude => {
            let selectable = |o: &&Offer| {
                o.driver.is_account()
                    || matches!(o.driver, DriverKind::Codex | DriverKind::OpenCode)
            };
            let on = |o: &'a Offer| o.model(&choice.model).map(|m| (o, m, Vec::new()));
            choice
                .account
                .as_deref()
                .and_then(|id| {
                    offers
                        .iter()
                        .filter(selectable)
                        .find(|o| o.instance.id == id)
                })
                .and_then(on)
                .or_else(|| offers.iter().filter(selectable).find_map(on))
        }
    }
}

/// `model` of `offer` with `options` kept to the ones it takes (each missing one its default)
/// and `mode` clamped to what the instance offers under the owner's ceiling for rooms.
fn clamped(
    offer: &Offer,
    model: &ModelDescriptor,
    options: &[OptionValue],
    mode: Option<RuntimeMode>,
    policy: ModePolicy,
) -> ModelSelection {
    let asked: Vec<models::OptionValue> = options
        .iter()
        .map(|o| models::OptionValue {
            id: o.id.clone(),
            value: o.value.clone(),
        })
        .collect();
    let options = models::clamp_options(model, &asked)
        .into_iter()
        .map(|o| OptionValue {
            id: o.id,
            value: o.value,
        })
        .collect();
    let mode = policy.effective(
        ModeScope::Room,
        mode,
        &offer.driver_modes,
        &offer.instance_modes,
    );
    ModelSelection {
        instance_id: offer.instance.id.clone(),
        model: model.id.clone(),
        options,
        mode: mode.map(|m| AccessMode::from(m.word())),
    }
}

fn apply_visibility_and_order(
    instance: &PickerInstance,
    model_order: &BTreeMap<String, Vec<String>>,
    hidden_models: &[ModelKey],
) -> PickerInstance {
    let mut updated = instance.clone();
    updated.models.retain(|model| {
        !hidden_models
            .iter()
            .any(|hidden| hidden.instance_id == updated.id && hidden.model == model.id)
    });
    if let Some(ordered_ids) = model_order.get(&updated.id) {
        updated.models.sort_by_key(|m| {
            ordered_ids
                .iter()
                .position(|wanted| wanted == &m.id)
                .unwrap_or(usize::MAX)
        });
    }
    updated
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

fn compute_err(err: ComputeError) -> PickerError {
    match err {
        ComputeError::Database(db) => PickerError::Database(db),
        other => PickerError::Invalid(other.to_string()),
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

fn synthesized_target(
    device: &str,
    instance_id: &str,
    driver: ComputeDriverKind,
    model: &str,
    options: BTreeMap<String, String>,
) -> ComputeTarget {
    let family = match driver {
        ComputeDriverKind::Claude | ComputeDriverKind::Http => "claude".to_owned(),
        ComputeDriverKind::Codex => "codex:~/.codex".to_owned(),
        ComputeDriverKind::OpenCode => "opencode:local".to_owned(),
        ComputeDriverKind::Acp => format!("acp:{instance_id}"),
    };
    ComputeTarget {
        device: device.to_owned(),
        instance_id: instance_id.to_owned(),
        driver,
        continuation_family: family,
        model: model.to_owned(),
        options,
        cost_class: opensecond_core::compute::CostClass::IncludedQuota,
        supports_native_swarm: matches!(driver, ComputeDriverKind::Claude),
        supports_guarded_gate: true,
    }
}

async fn resolve_or_synthesize_target(
    compute: &ComputeService,
    instance_id: &str,
    device: Option<&str>,
    model: &str,
    options: BTreeMap<String, String>,
) -> Result<ComputeTarget, PickerError> {
    if let Some(target) = compute
        .target_from_picker_selection(instance_id, device, model, options.clone())
        .await
        .map_err(compute_err)?
    {
        return Ok(target);
    }
    let trimmed = model.trim();
    let driver = if instance_id == "acp" || crate::services::providers::runs_on_acp(trimmed, &[]) {
        ComputeDriverKind::Acp
    } else if trimmed.starts_with("gpt") || trimmed.starts_with('o') {
        ComputeDriverKind::Codex
    } else if trimmed.contains('/') {
        ComputeDriverKind::OpenCode
    } else {
        ComputeDriverKind::Claude
    };
    Ok(synthesized_target(
        device.unwrap_or(SERVER_DEVICE),
        instance_id.trim(),
        driver,
        trimmed,
        options,
    ))
}

/// A model as the picker shows it.
fn model_to_wire(model: &ModelDescriptor) -> PickerModel {
    PickerModel {
        id: model.id.clone(),
        name: model.name.clone(),
        short_name: model.short_name.clone(),
        is_default: model.is_default,
        options: model.options.iter().map(option_to_wire).collect(),
    }
}

/// An option as the picker shows it.
fn option_to_wire(option: &OptionDescriptor) -> ModelOptionSpec {
    match option {
        OptionDescriptor::Select {
            id,
            label,
            choices,
            default,
            role,
        } => ModelOptionSpec {
            kind: OptionKind::Select,
            id: id.clone(),
            label: label.clone(),
            role: role.map(|role| match role {
                models::OptionRole::Reasoning => OptionRole::Reasoning,
            }),
            choices: choices
                .iter()
                .map(|c| Choice {
                    value: c.value.clone(),
                    label: c.label.clone(),
                })
                .collect(),
            default: default.clone(),
        },
        OptionDescriptor::Boolean { id, label, default } => ModelOptionSpec {
            kind: OptionKind::Boolean,
            id: id.clone(),
            label: label.clone(),
            role: None,
            choices: Vec::new(),
            default: Some(default.to_string()),
        },
    }
}

/// Default model ids offered for `codex` instances when `config.models` is empty.
const CODEX_DEFAULT_MODELS: &[&str] = &["gpt-5.4", "gpt-5.4-mini", "o3"];

/// Default model id offered for `opencode` instances when `config.models` is empty.
const OPENCODE_DEFAULT_MODELS: &[&str] = &["opencode/default"];

/// Builds model descriptors from `instance.config["models"]`, falling back to `defaults` if
/// empty.
fn configured_or_default_models(
    instance: &ProviderInstance,
    driver: &DriverKind,
    defaults: &[&str],
) -> Vec<ModelDescriptor> {
    let mut ids: Vec<String> = Vec::new();
    if let Some(ConfigValue::List(listed)) = instance.config.get("models") {
        for id in listed {
            let trimmed = id.trim();
            if !trimmed.is_empty() && !ids.iter().any(|existing| existing == trimmed) {
                ids.push(trimmed.to_owned());
            }
        }
    }
    if ids.is_empty() {
        ids.extend(defaults.iter().map(|&id| id.to_owned()));
    }
    ids.iter()
        .enumerate()
        .map(|(at, id)| models::describe(driver, id, &[], at == 0))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use opensecond_api::providers::{ProviderDriver, ProviderHealth};

    use super::*;

    fn provider_instance(id: &str, driver: &DriverKind) -> ProviderInstance {
        ProviderInstance {
            id: id.to_owned(),
            driver: ProviderDriver::from(driver.as_str()),
            continuation_family: String::new(),
            device: "pc".to_owned(),
            label: id.to_owned(),
            initials: "DV".to_owned(),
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
            health: ProviderHealth::default(),
            source: ProviderSource::Runner,
            config: BTreeMap::new(),
            secrets: BTreeMap::new(),
            env: Vec::new(),
            modes: Vec::new(),
            registry: None,
        }
    }

    fn offer(
        driver: DriverKind,
        models: Vec<ModelDescriptor>,
        instance_modes: &[RuntimeMode],
    ) -> Offer {
        Offer {
            instance: PickerInstance {
                id: "dsh".to_owned(),
                driver: ProviderDriver::from(driver.as_str()),
                device: "pc".to_owned(),
                label: "Dev shell".to_owned(),
                initials: "DS".to_owned(),
                accent: None,
                auth: ProviderAuth::Unknown,
                available: true,
                why: None,
                models: Vec::new(),
                modes: Vec::new(),
            },
            driver_modes: descriptor(&driver).unwrap().modes.to_vec(),
            instance_modes: instance_modes.to_vec(),
            driver,
            models,
            ids: Vec::new(),
        }
    }

    fn value(id: &str, v: &str) -> OptionValue {
        OptionValue {
            id: id.to_owned(),
            value: v.to_owned(),
        }
    }

    #[test]
    fn a_selection_is_clamped_to_its_model_and_the_ceiling() {
        let claude = offer(
            DriverKind::Claude,
            vec![models::describe(
                &DriverKind::Claude,
                "claude-opus-5-5",
                &[],
                true,
            )],
            &[],
        );
        let model = &claude.models[0];
        let policy = ModePolicy {
            rooms: RuntimeMode::Auto,
            agents: RuntimeMode::AutoEdits,
        };
        let s = clamped(
            &claude,
            model,
            &[value("effort", "ludicrous")],
            Some(RuntimeMode::Full),
            policy,
        );
        assert_eq!(s.options, [value("effort", "high")]);
        assert_eq!(s.mode, Some(AccessMode::Auto));
        let s = clamped(&claude, model, &[value("effort", "max")], None, policy);
        assert_eq!(s.options, [value("effort", "max")]);
        assert_eq!(s.mode, Some(AccessMode::Auto));

        let narrow = offer(
            DriverKind::Claude,
            claude.models.clone(),
            &[RuntimeMode::Supervised, RuntimeMode::AutoEdits],
        );
        let s = clamped(
            &narrow,
            model,
            &[],
            Some(RuntimeMode::Full),
            ModePolicy::default(),
        );
        assert_eq!(s.mode, Some(AccessMode::AutoEdits));
    }

    #[test]
    fn a_leveled_acp_choice_reads_as_its_model_at_that_level() {
        let ids: Vec<String> = ["gemini-4-neon", "gemini-4-neon-low", "gemini-4-neon-high"]
            .map(str::to_owned)
            .to_vec();
        let grouped = models::acp_models(&ids);
        let acp = offer(
            DriverKind::Acp,
            vec![models::describe(
                &DriverKind::Acp,
                &grouped[0].0,
                &grouped[0].1,
                true,
            )],
            &[],
        );
        let offers = [acp];
        let choice = ModelChoice {
            provider: Provider::Gemini,
            model: "gemini-4-neon-high".to_owned(),
            account: None,
        };
        let (o, m, options) = from_choice(&choice, &offers).unwrap();
        assert_eq!(
            (o.instance.id.as_str(), m.id.as_str()),
            ("dsh", "gemini-4-neon")
        );
        assert_eq!(options, [value("effort", "high")]);
        let other = ModelChoice {
            model: "qwen-coder".to_owned(),
            ..choice
        };
        assert!(from_choice(&other, &offers).is_none());
    }

    #[test]
    fn options_read_as_the_picker_renders_them() {
        let m = models::describe(&DriverKind::Claude, "claude-opus-5-5", &[], true);
        let wire = serde_json::to_value(model_to_wire(&m)).unwrap();
        assert_eq!(wire["shortName"], "Opus 5.5");
        assert_eq!(wire["isDefault"], true);
        assert_eq!(wire["options"][0]["id"], "effort");
        assert_eq!(wire["options"][0]["label"], "Effort");
        assert_eq!(wire["options"][0]["role"], "reasoning");
        assert_eq!(wire["options"][0]["default"], "high");
        assert_eq!(wire["options"][0]["choices"].as_array().unwrap().len(), 5);
    }

    #[test]
    fn codex_and_opencode_models_fall_back_and_resolve_choices() {
        let codex_instance = provider_instance("codex-work", &DriverKind::Codex);
        let codex_models =
            configured_or_default_models(&codex_instance, &DriverKind::Codex, CODEX_DEFAULT_MODELS);
        let codex_ids: Vec<&str> = codex_models.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(codex_ids, ["gpt-5.4", "gpt-5.4-mini", "o3"]);
        assert!(codex_models[0].is_default);
        assert!(
            codex_models[0].options.iter().any(
                |o| matches!(o, OptionDescriptor::Select { id, .. } if id == models::REASONING)
            )
        );

        let mut custom_opencode = provider_instance("opencode-local", &DriverKind::OpenCode);
        let default_opencode = configured_or_default_models(
            &custom_opencode,
            &DriverKind::OpenCode,
            OPENCODE_DEFAULT_MODELS,
        );
        assert_eq!(default_opencode.len(), 1);
        assert_eq!(default_opencode[0].id, "opencode/default");

        custom_opencode.config.insert(
            "models".to_owned(),
            ConfigValue::List(vec!["anthropic/claude-sonnet-4".to_owned()]),
        );
        let custom_models = configured_or_default_models(
            &custom_opencode,
            &DriverKind::OpenCode,
            OPENCODE_DEFAULT_MODELS,
        );
        assert_eq!(custom_models.len(), 1);
        assert_eq!(custom_models[0].id, "anthropic/claude-sonnet-4");

        let mut codex_offer = offer(DriverKind::Codex, codex_models, &[]);
        codex_offer.instance.id = "codex-work".to_owned();
        let mut opencode_offer = offer(DriverKind::OpenCode, custom_models, &[]);
        opencode_offer.instance.id = "opencode-local".to_owned();
        let offers = [codex_offer, opencode_offer];

        let (resolved_codex, codex_model, _) = from_choice(
            &ModelChoice {
                provider: Provider::Claude,
                model: "gpt-5.4".to_owned(),
                account: Some("codex-work".to_owned()),
            },
            &offers,
        )
        .unwrap();
        assert_eq!(resolved_codex.instance.id, "codex-work");
        assert_eq!(codex_model.id, "gpt-5.4");

        let (resolved_oc, oc_model, _) = from_choice(
            &ModelChoice {
                provider: Provider::Claude,
                model: "anthropic/claude-sonnet-4".to_owned(),
                account: Some("opencode-local".to_owned()),
            },
            &offers,
        )
        .unwrap();
        assert_eq!(resolved_oc.instance.id, "opencode-local");
        assert_eq!(oc_model.id, "anthropic/claude-sonnet-4");
    }
}
