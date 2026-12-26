//! Persisted compute policies, Space compute grants & profiles, Agent Brains, and fleet
//! target health hysteresis state (`compute_policies`, `space_compute_configs`,
//! `space_compute_grants`, `agent_brains`, `compute_target_health`).

use std::collections::BTreeMap;

use jiff::Timestamp;
use opensecond_compute::{
    AccountHealthState, ComputePolicy, ComputeTarget, PolicyTier, SpaceComputeGrant, WorkerProfile,
};
use opensecond_core::SpaceId;
use opensecond_core::compute::{AgentBrain, SpaceComputeConfig};
use opensecond_core::providers::RuntimeMode;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
};

use crate::entity::{
    agent_brain, compute_policy, compute_target_health, space_compute_config, space_compute_grant,
};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// One persisted [`ComputePolicy`] and its creation/update timestamps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredComputePolicy {
    /// Ordered cross-provider fallback policy.
    pub policy: ComputePolicy,
    /// When created.
    pub created_at: Timestamp,
    /// When last updated.
    pub updated_at: Timestamp,
}

/// Manages persisted compute policies, Space compute configurations/grants, Agent Brains, and
/// fleet target hysteresis health state.
#[derive(Clone, Debug)]
pub struct ComputeStore {
    conn: DatabaseConnection,
}

impl ComputeStore {
    pub(crate) const fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Lists all configured [`ComputePolicy`] definitions sorted by label then id.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn list_policies(&self) -> Result<Vec<StoredComputePolicy>, DbError> {
        let rows = compute_policy::Entity::find()
            .order_by_asc(compute_policy::Column::Label)
            .order_by_asc(compute_policy::Column::Id)
            .all(&self.conn)
            .await?;
        rows.into_iter().map(policy_from_row).collect()
    }

    /// Loads one [`ComputePolicy`] by `id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn get_policy(&self, id: &str) -> Result<Option<StoredComputePolicy>, DbError> {
        compute_policy::Entity::find_by_id(id.to_owned())
            .one(&self.conn)
            .await?
            .map(policy_from_row)
            .transpose()
    }

    /// Creates or replaces a [`ComputePolicy`], preserving `created_at` when updating.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::InstantOutOfRange`].
    pub async fn upsert_policy(
        &self,
        policy: &ComputePolicy,
        now: Timestamp,
    ) -> Result<StoredComputePolicy, DbError> {
        let now_ms = millis(now);
        let tiers_json = serde_json::to_string(&policy.tiers).map_err(|e| DbError::Setting {
            key: format!("compute_policies.{}.tiers_json", policy.id),
            source: e,
        })?;
        let txn = begin_write(&self.conn).await?;
        let created_at = compute_policy::Entity::find_by_id(policy.id.clone())
            .one(&txn)
            .await?
            .map_or(now_ms, |row| row.created_at);
        let model = compute_policy::ActiveModel {
            id: Set(policy.id.clone()),
            label: Set(policy.label.clone()),
            tiers_json: Set(tiers_json),
            max_cooldown_ms: Set(policy.max_cooldown_ms),
            allow_cross_provider_handoff: Set(policy.allow_cross_provider_handoff),
            created_at: Set(created_at),
            updated_at: Set(now_ms),
        };
        compute_policy::Entity::insert(model)
            .on_conflict(
                OnConflict::column(compute_policy::Column::Id)
                    .update_columns([
                        compute_policy::Column::Label,
                        compute_policy::Column::TiersJson,
                        compute_policy::Column::MaxCooldownMs,
                        compute_policy::Column::AllowCrossProviderHandoff,
                        compute_policy::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec(&txn)
            .await?;
        let saved = compute_policy::Entity::find_by_id(policy.id.clone())
            .one(&txn)
            .await?
            .ok_or_else(|| DbError::CorruptValue {
                column: "compute_policies.id",
                value: policy.id.clone(),
            })?;
        txn.commit().await?;
        policy_from_row(saved)
    }

    /// Deletes a [`ComputePolicy`] by `id`. Returns `true` if a row existed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_policy(&self, id: &str) -> Result<bool, DbError> {
        let res = compute_policy::Entity::delete_by_id(id.to_owned())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// Whether `id` is currently referenced by any [`AgentBrain`] or Space compute binding.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn is_policy_in_use(&self, id: &str) -> Result<bool, DbError> {
        let brain_hit = agent_brain::Entity::find()
            .filter(agent_brain::Column::PolicyId.eq(id))
            .one(&self.conn)
            .await?
            .is_some();
        if brain_hit {
            return Ok(true);
        }
        let space_rows = space_compute_config::Entity::find().all(&self.conn).await?;
        for row in space_rows {
            if row.default_chat_policy_id.as_deref() == Some(id) {
                return Ok(true);
            }
            let map: BTreeMap<WorkerProfile, String> =
                serde_json::from_str(&row.worker_policies_json).map_err(|_| {
                    DbError::CorruptValue {
                        column: "space_compute_configs.worker_policies_json",
                        value: row.worker_policies_json.clone(),
                    }
                })?;
            if map.values().any(|policy_id| policy_id == id) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Loads the compute configuration for `space_id`, if any.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn get_space_config(
        &self,
        space_id: SpaceId,
    ) -> Result<Option<SpaceComputeConfig>, DbError> {
        space_compute_config::Entity::find_by_id(space_id.get())
            .one(&self.conn)
            .await?
            .map(space_config_from_row)
            .transpose()
    }

    /// Lists all explicit [`SpaceComputeGrant`] entries for `space_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn list_space_grants(
        &self,
        space_id: SpaceId,
    ) -> Result<Vec<SpaceComputeGrant>, DbError> {
        let rows = space_compute_grant::Entity::find()
            .filter(space_compute_grant::Column::SpaceId.eq(space_id.get()))
            .order_by_asc(space_compute_grant::Column::Device)
            .order_by_asc(space_compute_grant::Column::InstanceId)
            .all(&self.conn)
            .await?;
        Ok(rows.into_iter().map(grant_from_row).collect())
    }

    /// Lists every explicit [`SpaceComputeGrant`] across all Spaces.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn all_space_grants(&self) -> Result<Vec<SpaceComputeGrant>, DbError> {
        let rows = space_compute_grant::Entity::find()
            .order_by_asc(space_compute_grant::Column::SpaceId)
            .order_by_asc(space_compute_grant::Column::Device)
            .order_by_asc(space_compute_grant::Column::InstanceId)
            .all(&self.conn)
            .await?;
        Ok(rows.into_iter().map(grant_from_row).collect())
    }

    /// Atomically replaces `space_id`'s compute configuration and explicit grants.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::Setting`].
    pub async fn set_space_config(
        &self,
        space_id: SpaceId,
        default_chat_policy_id: Option<&str>,
        worker_policies: &BTreeMap<WorkerProfile, String>,
        grants: &[SpaceComputeGrant],
        explicit_grants: bool,
        now: Timestamp,
    ) -> Result<SpaceComputeConfig, DbError> {
        let now_ms = millis(now);
        let worker_policies_json =
            serde_json::to_string(worker_policies).map_err(|e| DbError::Setting {
                key: format!(
                    "space_compute_configs.{}.worker_policies_json",
                    space_id.get()
                ),
                source: e,
            })?;
        let txn = begin_write(&self.conn).await?;
        space_compute_config::Entity::insert(space_compute_config::ActiveModel {
            space_id: Set(space_id.get()),
            default_chat_policy_id: Set(default_chat_policy_id.map(str::to_owned)),
            worker_policies_json: Set(worker_policies_json),
            explicit_grants: Set(explicit_grants),
            updated_at: Set(now_ms),
        })
        .on_conflict(
            OnConflict::column(space_compute_config::Column::SpaceId)
                .update_columns([
                    space_compute_config::Column::DefaultChatPolicyId,
                    space_compute_config::Column::WorkerPoliciesJson,
                    space_compute_config::Column::ExplicitGrants,
                    space_compute_config::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(&txn)
        .await?;

        space_compute_grant::Entity::delete_many()
            .filter(space_compute_grant::Column::SpaceId.eq(space_id.get()))
            .exec(&txn)
            .await?;

        for grant in grants {
            space_compute_grant::Entity::insert(space_compute_grant::ActiveModel {
                space_id: Set(space_id.get()),
                device: Set(grant.device.clone()),
                instance_id: Set(grant.instance_id.clone()),
                created_at: Set(now_ms),
            })
            .on_conflict(
                OnConflict::columns([
                    space_compute_grant::Column::SpaceId,
                    space_compute_grant::Column::Device,
                    space_compute_grant::Column::InstanceId,
                ])
                .do_nothing()
                .to_owned(),
            )
            .exec_without_returning(&txn)
            .await?;
        }
        let saved = space_compute_config::Entity::find_by_id(space_id.get())
            .one(&txn)
            .await?
            .ok_or_else(|| DbError::CorruptValue {
                column: "space_compute_configs.space_id",
                value: space_id.get().to_string(),
            })?;
        txn.commit().await?;
        space_config_from_row(saved)
    }

    /// Idempotently inserts one explicit [`SpaceComputeGrant`] for `(space_id, device, instance_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn add_space_grant(
        &self,
        space_id: SpaceId,
        device: &str,
        instance_id: &str,
        now: Timestamp,
    ) -> Result<(), DbError> {
        space_compute_grant::Entity::insert(space_compute_grant::ActiveModel {
            space_id: Set(space_id.get()),
            device: Set(device.to_owned()),
            instance_id: Set(instance_id.to_owned()),
            created_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::columns([
                space_compute_grant::Column::SpaceId,
                space_compute_grant::Column::Device,
                space_compute_grant::Column::InstanceId,
            ])
            .do_nothing()
            .to_owned(),
        )
        .exec_without_returning(&self.conn)
        .await?;
        Ok(())
    }

    /// Loads one Team Lead's persistent [`AgentBrain`], if configured.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn get_brain(&self, agent_id: &str) -> Result<Option<AgentBrain>, DbError> {
        agent_brain::Entity::find_by_id(agent_id.to_owned())
            .one(&self.conn)
            .await?
            .map(brain_from_row)
            .transpose()
    }

    /// Lists all persisted [`AgentBrain`] entries sorted by `agent_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn list_brains(&self) -> Result<Vec<AgentBrain>, DbError> {
        let rows = agent_brain::Entity::find()
            .order_by_asc(agent_brain::Column::AgentId)
            .all(&self.conn)
            .await?;
        rows.into_iter().map(brain_from_row).collect()
    }

    /// Persists an [`AgentBrain`] configuration.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], [`DbError::CorruptValue`], or [`DbError::Setting`].
    pub async fn set_brain(
        &self,
        brain: &AgentBrain,
        now: Timestamp,
    ) -> Result<AgentBrain, DbError> {
        let now_ms = millis(now);
        let primary_json = brain
            .primary
            .as_ref()
            .map(|target| {
                serde_json::to_string(target).map_err(|e| DbError::Setting {
                    key: format!("agent_brains.{}.primary_json", brain.agent_id),
                    source: e,
                })
            })
            .transpose()?;
        let options_json = serde_json::to_string(&brain.options).map_err(|e| DbError::Setting {
            key: format!("agent_brains.{}.options_json", brain.agent_id),
            source: e,
        })?;
        let work_json = brain
            .work
            .as_ref()
            .map(|target| {
                serde_json::to_string(target).map_err(|e| DbError::Setting {
                    key: format!("agent_brains.{}.work_json", brain.agent_id),
                    source: e,
                })
            })
            .transpose()?;
        let work_options_json =
            serde_json::to_string(&brain.work_options).map_err(|e| DbError::Setting {
                key: format!("agent_brains.{}.work_options_json", brain.agent_id),
                source: e,
            })?;
        let preferred_accounts_json =
            serde_json::to_string(&brain.preferred_accounts).map_err(|e| DbError::Setting {
                key: format!("agent_brains.{}.preferred_accounts_json", brain.agent_id),
                source: e,
            })?;
        let mode = brain.mode.map(|m| m.word().to_owned());

        agent_brain::Entity::insert(agent_brain::ActiveModel {
            agent_id: Set(brain.agent_id.clone()),
            primary_json: Set(primary_json),
            policy_id: Set(brain.policy_id.clone()),
            options_json: Set(options_json),
            work_json: Set(work_json),
            work_options_json: Set(work_options_json),
            low_effort_events: Set(brain.low_effort_events),
            strict_provider: Set(brain.strict_provider),
            preferred_accounts_json: Set(preferred_accounts_json),
            mode: Set(mode),
            updated_at: Set(now_ms),
        })
        .on_conflict(
            OnConflict::column(agent_brain::Column::AgentId)
                .update_columns([
                    agent_brain::Column::PrimaryJson,
                    agent_brain::Column::PolicyId,
                    agent_brain::Column::OptionsJson,
                    agent_brain::Column::WorkJson,
                    agent_brain::Column::WorkOptionsJson,
                    agent_brain::Column::LowEffortEvents,
                    agent_brain::Column::StrictProvider,
                    agent_brain::Column::PreferredAccountsJson,
                    agent_brain::Column::Mode,
                    agent_brain::Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(&self.conn)
        .await?;

        let saved = agent_brain::Entity::find_by_id(brain.agent_id.clone())
            .one(&self.conn)
            .await?
            .ok_or_else(|| DbError::CorruptValue {
                column: "agent_brains.agent_id",
                value: brain.agent_id.clone(),
            })?;
        brain_from_row(saved)
    }

    /// Removes the [`AgentBrain`] row for `agent_id`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_brain(&self, agent_id: &str) -> Result<bool, DbError> {
        let res = agent_brain::Entity::delete_by_id(agent_id.to_owned())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected > 0)
    }

    /// Lists all persisted hysteresis [`AccountHealthState`] entries keyed by `(device, instance_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn list_target_health(
        &self,
    ) -> Result<Vec<((String, String), AccountHealthState)>, DbError> {
        let rows = compute_target_health::Entity::find()
            .order_by_asc(compute_target_health::Column::Device)
            .order_by_asc(compute_target_health::Column::InstanceId)
            .all(&self.conn)
            .await?;
        rows.into_iter().map(health_from_row).collect()
    }

    /// Reads the persisted [`AccountHealthState`] for `(device, instance_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::CorruptValue`].
    pub async fn get_target_health(
        &self,
        device: &str,
        instance_id: &str,
    ) -> Result<Option<AccountHealthState>, DbError> {
        compute_target_health::Entity::find_by_id((device.to_owned(), instance_id.to_owned()))
            .one(&self.conn)
            .await?
            .map(|row| health_from_row(row).map(|(_, state)| state))
            .transpose()
    }

    /// Persists the [`AccountHealthState`] for `(device, instance_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::Setting`].
    pub async fn set_target_health(
        &self,
        device: &str,
        instance_id: &str,
        health: &AccountHealthState,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let health_json = serde_json::to_string(health).map_err(|e| DbError::Setting {
            key: format!("compute_target_health.{device}.{instance_id}"),
            source: e,
        })?;
        compute_target_health::Entity::insert(compute_target_health::ActiveModel {
            device: Set(device.to_owned()),
            instance_id: Set(instance_id.to_owned()),
            health_json: Set(health_json),
            updated_at: Set(millis(now)),
        })
        .on_conflict(
            OnConflict::columns([
                compute_target_health::Column::Device,
                compute_target_health::Column::InstanceId,
            ])
            .update_columns([
                compute_target_health::Column::HealthJson,
                compute_target_health::Column::UpdatedAt,
            ])
            .to_owned(),
        )
        .exec(&self.conn)
        .await?;
        Ok(())
    }

    /// Deletes the persisted [`AccountHealthState`] for `(device, instance_id)`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_target_health(
        &self,
        device: &str,
        instance_id: &str,
    ) -> Result<bool, DbError> {
        let res = compute_target_health::Entity::delete_by_id((
            device.to_owned(),
            instance_id.to_owned(),
        ))
        .exec(&self.conn)
        .await?;
        Ok(res.rows_affected > 0)
    }
}

fn policy_from_row(row: compute_policy::Model) -> Result<StoredComputePolicy, DbError> {
    let tiers: Vec<PolicyTier> =
        serde_json::from_str(&row.tiers_json).map_err(|_| DbError::CorruptValue {
            column: "compute_policies.tiers_json",
            value: row.tiers_json.clone(),
        })?;
    Ok(StoredComputePolicy {
        policy: ComputePolicy {
            id: row.id,
            label: row.label,
            tiers,
            max_cooldown_ms: row.max_cooldown_ms,
            allow_cross_provider_handoff: row.allow_cross_provider_handoff,
        },
        created_at: instant(row.created_at)?,
        updated_at: instant(row.updated_at)?,
    })
}

fn space_config_from_row(row: space_compute_config::Model) -> Result<SpaceComputeConfig, DbError> {
    let worker_policies: BTreeMap<WorkerProfile, String> =
        serde_json::from_str(&row.worker_policies_json).map_err(|_| DbError::CorruptValue {
            column: "space_compute_configs.worker_policies_json",
            value: row.worker_policies_json.clone(),
        })?;
    Ok(SpaceComputeConfig {
        space_id: SpaceId::new(row.space_id),
        default_chat_policy_id: row.default_chat_policy_id,
        worker_policies,
        explicit_grants: row.explicit_grants,
        updated_at: Some(row.updated_at),
    })
}

fn grant_from_row(row: space_compute_grant::Model) -> SpaceComputeGrant {
    SpaceComputeGrant {
        space_id: row.space_id,
        device: row.device,
        instance_id: row.instance_id,
    }
}

fn brain_from_row(row: agent_brain::Model) -> Result<AgentBrain, DbError> {
    let primary: Option<ComputeTarget> = row
        .primary_json
        .as_deref()
        .map(|raw| {
            serde_json::from_str(raw).map_err(|_| DbError::CorruptValue {
                column: "agent_brains.primary_json",
                value: raw.to_owned(),
            })
        })
        .transpose()?;
    let options: BTreeMap<String, String> =
        serde_json::from_str(&row.options_json).map_err(|_| DbError::CorruptValue {
            column: "agent_brains.options_json",
            value: row.options_json.clone(),
        })?;
    let work: Option<ComputeTarget> = row
        .work_json
        .as_deref()
        .map(|raw| {
            serde_json::from_str(raw).map_err(|_| DbError::CorruptValue {
                column: "agent_brains.work_json",
                value: raw.to_owned(),
            })
        })
        .transpose()?;
    let work_options: BTreeMap<String, String> = serde_json::from_str(&row.work_options_json)
        .map_err(|_| DbError::CorruptValue {
            column: "agent_brains.work_options_json",
            value: row.work_options_json.clone(),
        })?;
    let preferred_accounts = if row.preferred_accounts_json.trim().is_empty() {
        Vec::new()
    } else {
        serde_json::from_str(&row.preferred_accounts_json).map_err(|_| DbError::CorruptValue {
            column: "agent_brains.preferred_accounts_json",
            value: row.preferred_accounts_json.clone(),
        })?
    };
    let mode = row
        .mode
        .as_deref()
        .map(|word| {
            RuntimeMode::parse(word).ok_or_else(|| DbError::CorruptValue {
                column: "agent_brains.mode",
                value: word.to_owned(),
            })
        })
        .transpose()?;
    Ok(AgentBrain {
        agent_id: row.agent_id,
        primary,
        policy_id: row.policy_id,
        options,
        work,
        work_options,
        low_effort_events: row.low_effort_events,
        strict_provider: row.strict_provider,
        preferred_accounts,
        mode,
        updated_at: Some(row.updated_at),
    })
}

fn health_from_row(
    row: compute_target_health::Model,
) -> Result<((String, String), AccountHealthState), DbError> {
    let health: AccountHealthState =
        serde_json::from_str(&row.health_json).map_err(|_| DbError::CorruptValue {
            column: "compute_target_health.health_json",
            value: row.health_json.clone(),
        })?;
    Ok(((row.device, row.instance_id), health))
}
