//! One-time idempotent startup migration from legacy picker/pin settings to compute policies,
//! Space compute configs, and Agent Brains.

use std::collections::BTreeMap;

use opensecond_api::providers::picker::{ModelSelection, OptionValue};
use opensecond_core::SpaceId;
use opensecond_core::agents::AgentId;
use opensecond_core::compute::{
    AgentBrain, ComputePolicy, ComputeTarget, DriverKind, PolicyTier, SpaceComputeGrant,
    WorkerProfile,
};
use opensecond_core::providers::RuntimeMode;
use opensecond_db::SettingKey;
use serde::Deserialize;

use super::{
    ComputeError, ComputeService, InventoryItem, PERSONAL_CHAT_POLICY_ID, PERSONAL_CODING_POLICY_ID,
};

const MIGRATED_KEY: SettingKey<bool> = SettingKey::new("compute_cutover_migrated_v1");
const LEGACY_DEFAULT_TASKS: SettingKey<ModelSelection> = SettingKey::new("picker-default-tasks");
const LEGACY_DEFAULT_CHAT: SettingKey<ModelSelection> = SettingKey::new("picker-default-chat");
const LEGACY_ASSISTANT_PIN: SettingKey<String> = SettingKey::new("assistant-pin");
const LEGACY_ASSISTANT_ON: SettingKey<serde_json::Value> = SettingKey::new("assistant-on");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LegacyRoomPick {
    instance_id: String,
    device: String,
    driver: String,
    model: String,
    #[serde(default)]
    options: Vec<OptionValue>,
    #[serde(default)]
    mode: Option<String>,
}

impl ComputeService {
    /// Idempotently migrates legacy `roomAccount:*`, `picker:*`, `picker-default-*`,
    /// `assistant-pin`, `assistant-on`, and `Space.default_model` records into `compute_policies`,
    /// `space_compute_configs`, `space_compute_grants`, and `agent_brains`.
    ///
    /// # Errors
    ///
    /// [`ComputeError`] if reading or writing database tables fails.
    #[expect(
        clippy::too_many_lines,
        reason = "single-pass idempotent migration over legacy stores"
    )]
    pub async fn migrate_legacy(&self) -> Result<(), ComputeError> {
        let settings = self.db().settings();
        if settings.get(&MIGRATED_KEY).await? == Some(true) {
            return Ok(());
        }

        let _ = settings.delete_prefix("roomAccount:").await?;
        let now = self.clock().now();
        let inventory = self.collect_inventory().await?;

        let legacy_tasks = settings.get(&LEGACY_DEFAULT_TASKS).await?;
        let legacy_chat = settings.get(&LEGACY_DEFAULT_CHAT).await?;
        let raw_pin = settings.get(&LEGACY_ASSISTANT_PIN).await?;
        let legacy_room_picks = settings.list_prefix("picker:").await?;
        let main_pick = legacy_room_picks
            .iter()
            .find(|(k, _)| k == "picker:1")
            .and_then(|(_, raw)| serde_json::from_str::<LegacyRoomPick>(raw).ok());

        // Grant existing enabled provider instances to Personal Space unless explicitly governed.
        let personal_cfg = self
            .db()
            .compute()
            .get_space_config(SpaceId::PERSONAL)
            .await?;
        let personal_explicit = personal_cfg.as_ref().is_some_and(|c| c.explicit_grants);
        let mut personal_grants = self
            .db()
            .compute()
            .list_space_grants(SpaceId::PERSONAL)
            .await?;
        if !personal_explicit {
            for item in inventory.iter().filter(|item| item.enabled) {
                if !personal_grants
                    .iter()
                    .any(|g| g.device == item.device && g.instance_id == item.instance_id)
                {
                    personal_grants.push(SpaceComputeGrant {
                        space_id: SpaceId::PERSONAL.get(),
                        device: item.device.clone(),
                        instance_id: item.instance_id.clone(),
                    });
                }
            }
        }

        let preferred_tasks = legacy_tasks
            .as_ref()
            .and_then(|sel| self.target_from_selection(sel, &inventory));

        let coding_policy = self
            .db()
            .compute()
            .get_policy(PERSONAL_CODING_POLICY_ID)
            .await?;
        if coding_policy.is_none()
            && let Some(policy) = self.build_policy_from_inventory(
                PERSONAL_CODING_POLICY_ID,
                "Personal Coding",
                preferred_tasks,
                &inventory,
            )
        {
            self.db().compute().upsert_policy(&policy, now).await?;
        }

        let chat_sel_target = legacy_chat.as_ref().map(|sel| {
            let target = self.target_from_selection(sel, &inventory);
            let opts = options_map(&sel.options);
            let mode = sel
                .mode
                .as_ref()
                .and_then(|m| RuntimeMode::parse(m.as_str()));
            (target, opts, mode)
        });
        let main_pick_target = main_pick.as_ref().map(|pick| {
            let core_driver = opensecond_core::providers::DriverKind::from(pick.driver.as_str());
            let driver = opensecond_core::compute::driver_to_compute(&core_driver);
            let target = self
                .find_target_with_model(
                    &pick.device,
                    &pick.instance_id,
                    Some(&pick.model),
                    &inventory,
                )
                .unwrap_or_else(|| {
                    self.synthesized_target(
                        &pick.device,
                        &pick.instance_id,
                        driver,
                        &pick.model,
                        options_map(&pick.options),
                    )
                });
            let mode = pick.mode.as_deref().and_then(RuntimeMode::parse);
            (target, options_map(&pick.options), mode)
        });
        let pin_target = raw_pin
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && *s != "auto")
            .and_then(|id| self.find_target_by_instance(id, &inventory));

        let (brain_primary, brain_options, brain_mode) =
            if let Some((target, opts, mode)) = main_pick_target {
                (Some(target), opts, mode)
            } else if let Some((target, opts, mode)) = chat_sel_target {
                (target, opts, mode)
            } else {
                (pin_target, BTreeMap::new(), None)
            };

        let chat_policy_exists = self
            .db()
            .compute()
            .get_policy(PERSONAL_CHAT_POLICY_ID)
            .await?
            .is_some();
        let mut created_chat_policy = chat_policy_exists;
        if !chat_policy_exists
            && let Some(policy) = self.build_policy_from_inventory(
                PERSONAL_CHAT_POLICY_ID,
                "Personal Chat",
                brain_primary.clone(),
                &inventory,
            )
        {
            self.db().compute().upsert_policy(&policy, now).await?;
            created_chat_policy = true;
        }

        let mut worker_policies = personal_cfg
            .as_ref()
            .map_or_default(|c| c.worker_policies.clone());
        if self
            .db()
            .compute()
            .get_policy(PERSONAL_CODING_POLICY_ID)
            .await?
            .is_some()
        {
            worker_policies
                .entry(WorkerProfile::Coding)
                .or_insert_with(|| PERSONAL_CODING_POLICY_ID.to_owned());
        }
        let default_chat_policy_id = personal_cfg
            .as_ref()
            .and_then(|c| c.default_chat_policy_id.clone())
            .or_else(|| created_chat_policy.then(|| PERSONAL_CHAT_POLICY_ID.to_owned()));

        self.db()
            .compute()
            .set_space_config(
                SpaceId::PERSONAL,
                default_chat_policy_id.as_deref(),
                &worker_policies,
                &personal_grants,
                personal_explicit,
                now,
            )
            .await?;

        if self
            .db()
            .compute()
            .get_brain(AgentId::MAIN.as_str())
            .await?
            .is_none()
            && (brain_primary.is_some()
                || created_chat_policy
                || !brain_options.is_empty()
                || brain_mode.is_some())
        {
            let brain = AgentBrain {
                agent_id: AgentId::MAIN.as_str().to_owned(),
                primary: brain_primary,
                policy_id: created_chat_policy.then(|| PERSONAL_CHAT_POLICY_ID.to_owned()),
                options: brain_options,
                work: None,
                work_options: BTreeMap::new(),
                low_effort_events: false,
                strict_provider: false,
                preferred_accounts: Vec::new(),
                mode: brain_mode,
                updated_at: None,
            };
            self.db().compute().set_brain(&brain, now).await?;
        }

        // Migrate Space.default_model for non-personal spaces into `space-{id}-chat`.
        for space in self.db().spaces().list().await? {
            if space.is_personal() {
                continue;
            }
            let Some(model) = space
                .default_model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty())
            else {
                continue;
            };
            let space_cfg = self.db().compute().get_space_config(space.id).await?;
            if space_cfg
                .as_ref()
                .and_then(|c| c.default_chat_policy_id.as_ref())
                .is_some()
            {
                continue;
            }
            let preferred = Self::target_for_model_hint(model, &inventory);
            let policy_id = format!("space-{}-chat", space.id.get());
            if let Some(policy) = self.build_policy_from_inventory(
                &policy_id,
                &format!("{} Chat", space.name),
                preferred,
                &inventory,
            ) {
                if self.db().compute().get_policy(&policy_id).await?.is_none() {
                    self.db().compute().upsert_policy(&policy, now).await?;
                }
                let grants = self.db().compute().list_space_grants(space.id).await?;
                let workers = space_cfg
                    .as_ref()
                    .map_or_default(|c| c.worker_policies.clone());
                let explicit = space_cfg.is_some_and(|c| c.explicit_grants);
                self.db()
                    .compute()
                    .set_space_config(space.id, Some(&policy_id), &workers, &grants, explicit, now)
                    .await?;
            }
        }

        // Clean up legacy picker settings and migrated keys.
        let _ = settings.delete_prefix("picker:").await?;
        let _ = settings.remove(&LEGACY_DEFAULT_TASKS).await?;
        let _ = settings.remove(&LEGACY_DEFAULT_CHAT).await?;
        let _ = settings.remove(&LEGACY_ASSISTANT_PIN).await?;
        let _ = settings.remove(&LEGACY_ASSISTANT_ON).await?;
        settings.set(&MIGRATED_KEY, &true).await?;
        Ok(())
    }

    fn target_from_selection(
        &self,
        sel: &ModelSelection,
        inventory: &[InventoryItem],
    ) -> Option<ComputeTarget> {
        let mut target = self
            .find_target_by_instance(&sel.instance_id, inventory)
            .map(|mut t| {
                if !sel.model.trim().is_empty() {
                    sel.model.trim().clone_into(&mut t.model);
                }
                t.options = options_map(&sel.options);
                t
            });
        if target.is_none() && !sel.instance_id.trim().is_empty() && !sel.model.trim().is_empty() {
            let driver = if sel.model.contains("gemini") {
                DriverKind::Acp
            } else if sel.model.contains("gpt") {
                DriverKind::Codex
            } else {
                DriverKind::Claude
            };
            target = Some(self.synthesized_target(
                "server",
                sel.instance_id.trim(),
                driver,
                sel.model.trim(),
                options_map(&sel.options),
            ));
        }
        target
    }

    fn target_for_model_hint(model: &str, inventory: &[InventoryItem]) -> Option<ComputeTarget> {
        let driver = if model.starts_with("gemini") {
            DriverKind::Acp
        } else if model.starts_with("gpt") || model.starts_with('o') {
            DriverKind::Codex
        } else if model.contains('/') {
            DriverKind::OpenCode
        } else {
            DriverKind::Claude
        };
        inventory
            .iter()
            .find(|item| item.enabled && item.driver == driver)
            .or_else(|| inventory.iter().find(|item| item.enabled))
            .map(|item| item.to_target(Some(model), BTreeMap::new()))
    }

    pub(crate) fn build_policy_from_inventory(
        &self,
        id: &str,
        label: &str,
        preferred: Option<ComputeTarget>,
        inventory: &[InventoryItem],
    ) -> Option<ComputePolicy> {
        let _ = self;
        let mut tiers = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut next_priority: u16 = 0;

        if let Some(target) = preferred {
            seen.insert((target.device.clone(), target.instance_id.clone()));
            tiers.push(PolicyTier {
                priority: next_priority,
                target,
                opt_in_only: false,
            });
            next_priority = next_priority.saturating_add(1);
        }

        for item in inventory.iter().filter(|i| i.enabled) {
            let key = (item.device.clone(), item.instance_id.clone());
            if !seen.insert(key) {
                continue;
            }
            tiers.push(PolicyTier {
                priority: next_priority,
                target: item.to_target(None, BTreeMap::new()),
                opt_in_only: item.opt_in,
            });
            next_priority = next_priority.saturating_add(1);
        }

        if tiers.is_empty() {
            return None;
        }
        Some(ComputePolicy {
            id: id.to_owned(),
            label: label.to_owned(),
            tiers,
            max_cooldown_ms: opensecond_core::compute::DEFAULT_MAX_COOLDOWN_MS,
            allow_cross_provider_handoff: true,
        })
    }
}

fn options_map(values: &[OptionValue]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for item in values {
        let key = item.id.trim();
        let val = item.value.trim();
        if !key.is_empty() && !val.is_empty() {
            map.insert(key.to_owned(), val.to_owned());
        }
    }
    map
}
