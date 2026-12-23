//! Unified failover pools and structured failover history (`/api/pools`).
//!
//! Server `--agent-accounts` are seeded into the `"server-claude"` pool policy on startup so both
//! server Claude accounts and runner multi-provider accounts share one [`PoolPolicy`] /
//! [`AccountPool`] model, one failover timeline (`failover_events`), and one API surface.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use jiff::Timestamp;
use opensecond_api::pools::{
    ContinuationOutcome as ApiContinuationOutcome, FailoverEventView, FailoverHistoryPage,
    FailoverHistoryQuery, PoolMemberView, PoolView, PoolWrite, PoolsPage,
};
use opensecond_api::providers::picker::PickerPool;
use opensecond_api::providers::{ProviderAuth, ProviderDriver, ProviderInstance, ProviderWrite};
use opensecond_core::account::{AccountUse, window};
use opensecond_core::failover::{AccountPool, FailoverEvent, Limit};
use opensecond_core::providers::pools::{
    DEFAULT_COOLDOWN_SECS, MAX_COOLDOWN_SECS, MIN_COOLDOWN_SECS, PoolError, PoolId, PoolMember,
    PoolPolicy,
};
use opensecond_core::providers::{DriverKind, InstanceId, ProviderRecord, initials};
use opensecond_core::{Clock, RoomId};
use opensecond_db::{
    DbError, FailoverEventStore, FailoverQuery, LogStore, PoolStore, SettingStore, StoredPool,
    UsageStore,
};

use crate::convert::{room_to_api, timestamp_to_api};
use crate::services::providers::{ProviderService, SERVER_DEVICE};

/// Id of the unified pool seeded from `--agent-accounts`.
pub const SERVER_CLAUDE_POOL_ID: &str = "server-claude";

#[derive(Clone, Debug)]
struct LivePoolEntry {
    pool: AccountPool,
    relink_on_failover: bool,
}

/// Shared live [`AccountPool`] state keyed by pool id so cooldowns survive policy updates and are
/// immediately visible to both runtime failover and `/api/providers` + `/api/pools`.
#[derive(Clone, Debug, Default)]
pub struct LivePools {
    inner: Arc<Mutex<BTreeMap<String, LivePoolEntry>>>,
}

impl LivePools {
    /// Creates an empty [`LivePools`] map.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, LivePoolEntry>> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Replaces/synchronizes the full live map from `policies`, preserving active cooldowns for any
    /// pool id still present.
    pub fn sync_all(&self, policies: &[PoolPolicy]) {
        let mut guard = self.lock();
        let wanted: BTreeSet<&str> = policies.iter().map(|p| p.id.as_str()).collect();
        guard.retain(|id, _| wanted.contains(id.as_str()));
        for policy in policies {
            match guard.get_mut(policy.id.as_str()) {
                Some(entry) => {
                    entry.pool.sync_policy(policy);
                    entry.relink_on_failover = policy.relink_on_failover;
                }
                None => {
                    guard.insert(
                        policy.id.to_string(),
                        LivePoolEntry {
                            pool: AccountPool::from_policy(policy),
                            relink_on_failover: policy.relink_on_failover,
                        },
                    );
                }
            }
        }
    }

    /// Synchronizes or inserts one pool's [`AccountPool`], preserving active cooldowns.
    pub fn upsert_policy(&self, policy: &PoolPolicy) {
        let mut guard = self.lock();
        match guard.get_mut(policy.id.as_str()) {
            Some(entry) => {
                entry.pool.sync_policy(policy);
                entry.relink_on_failover = policy.relink_on_failover;
            }
            None => {
                guard.insert(
                    policy.id.to_string(),
                    LivePoolEntry {
                        pool: AccountPool::from_policy(policy),
                        relink_on_failover: policy.relink_on_failover,
                    },
                );
            }
        }
    }

    /// Removes `pool_id` from live pool state.
    pub fn remove(&self, pool_id: &str) {
        self.lock().remove(pool_id);
    }

    /// Whether `pool_id` permits transcript relinking on failover (defaults to `true` if absent).
    #[must_use]
    pub fn relink_on_failover(&self, pool_id: &str) -> bool {
        self.lock()
            .get(pool_id)
            .is_none_or(|entry| entry.relink_on_failover)
    }

    /// Reads `pool_id` synchronously under the lock.
    pub fn with_pool<R>(&self, pool_id: &str, f: impl FnOnce(&AccountPool) -> R) -> Option<R> {
        self.lock().get(pool_id).map(|entry| f(&entry.pool))
    }

    /// Reads `pool_id` if present, returning `Err(f)` unchanged otherwise.
    ///
    /// # Errors
    ///
    /// Returns `Err(f)` when `pool_id` is not registered in this [`LivePools`] map.
    pub fn try_with_pool<F, R>(&self, pool_id: &str, f: F) -> Result<R, F>
    where
        F: FnOnce(&AccountPool) -> R,
    {
        if let Some(entry) = self.lock().get(pool_id) {
            Ok(f(&entry.pool))
        } else {
            Err(f)
        }
    }

    /// Mutates `pool_id` synchronously under the lock (e.g., `mark_out`, `choose`, `remove`).
    pub fn with_pool_mut<R>(
        &self,
        pool_id: &str,
        f: impl FnOnce(&mut AccountPool) -> R,
    ) -> Option<R> {
        self.lock().get_mut(pool_id).map(|entry| f(&mut entry.pool))
    }

    /// Mutates `pool_id` if present, returning `Err(f)` unchanged otherwise.
    ///
    /// # Errors
    ///
    /// Returns `Err(f)` when `pool_id` is not registered in this [`LivePools`] map.
    pub fn try_with_pool_mut<F, R>(&self, pool_id: &str, f: F) -> Result<R, F>
    where
        F: FnOnce(&mut AccountPool) -> R,
    {
        if let Some(entry) = self.lock().get_mut(pool_id) {
            Ok(f(&mut entry.pool))
        } else {
            Err(f)
        }
    }

    /// Finds an active cooldown across live pools that contain `(device, instance_id)`.
    #[must_use]
    pub fn active_limit(
        &self,
        policies: &[PoolPolicy],
        device: &str,
        instance_id: &str,
        now: Timestamp,
    ) -> Option<Limit> {
        let guard = self.lock();
        for policy in policies {
            if policy
                .members
                .iter()
                .any(|m| m.device == device && m.instance_id.as_str() == instance_id)
                && let Some(entry) = guard.get(policy.id.as_str())
                && let Some(limit) = entry.pool.limit(instance_id, now)
            {
                return Some(limit.clone());
            }
        }
        None
    }
}

/// Dependencies needed to build [`PoolService`].
#[derive(Clone, Debug)]
pub struct PoolParts {
    /// Stored pool policies.
    pub pools: PoolStore,
    /// Structured failover timeline store.
    pub failover_events: FailoverEventStore,
    /// Usage readings from runners.
    pub usage: UsageStore,
    /// Owner settings (`REMOVED_AGENT_ACCOUNTS`, etc.).
    pub settings: SettingStore,
    /// Activity/audit log store.
    pub log: LogStore,
    /// Provider inventory and runner `PUT /providers/{id}` sync.
    pub providers: ProviderService,
    /// Shared live cooldown state.
    pub live_pools: LivePools,
    /// Server clock.
    pub clock: Arc<dyn Clock>,
}

/// Why a pool request or failover history query could not be completed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PoolServiceError {
    /// Validation error (bad label, cooldown range, incompatible family, duplicate member, device mismatch).
    #[error("{0}")]
    Validation(String),
    /// A pool with this id already exists (`POST /api/pools`).
    #[error("{0}")]
    Conflict(String),
    /// Pool id or a referenced `(device, instanceId)` member does not exist.
    #[error("{0}")]
    NotFound(String),
    /// Database error.
    #[error("database error")]
    Database(#[from] DbError),
}

/// Manages unified failover pools, live cooldowns, runner member synchronization, and failover
/// history.
#[derive(Clone, Debug)]
pub struct PoolService {
    parts: Arc<PoolParts>,
}

impl PoolService {
    /// Creates a new [`PoolService`] from `parts`.
    #[must_use]
    pub fn new(parts: PoolParts) -> Self {
        Self {
            parts: Arc::new(parts),
        }
    }

    /// Shared live cooldown map for all configured pools.
    #[must_use]
    pub fn live_pools(&self) -> &LivePools {
        &self.parts.live_pools
    }

    /// Resolves `(pool_id, continuation_family)` for `(device, instance_id)` from stored pools
    /// without hitting runner RPCs.
    pub async fn pool_for_member(
        &self,
        device: &str,
        instance_id: &str,
    ) -> Option<(String, String)> {
        let stored = self.parts.pools.all().await.ok()?;
        stored
            .into_iter()
            .find(|entry| {
                entry
                    .policy
                    .members
                    .iter()
                    .any(|m| m.device == device && m.instance_id.as_str() == instance_id)
            })
            .map(|entry| {
                (
                    entry.policy.id.to_string(),
                    entry.policy.continuation_family,
                )
            })
    }

    /// Seeds `"server-claude"` from configured server `--agent-accounts` (excluding any in
    /// [`opensecond_db::REMOVED_AGENT_ACCOUNTS`]) via [`PoolPolicy::from_agent_accounts`] and
    /// loads all stored pools into [`LivePools`].
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading settings or pools fails.
    pub async fn seed_from_agent_accounts(&self, raw_accounts: &[String]) -> Result<(), DbError> {
        let removed = self.parts.settings.removed_agent_accounts().await?;
        if let Some(policy) = PoolPolicy::from_agent_accounts(raw_accounts, &removed) {
            let inserted = self
                .parts
                .pools
                .seed_if_absent(&policy, self.parts.clock.now())
                .await?;
            if inserted {
                tracing::info!(
                    pool = %policy.id,
                    members = policy.members.len(),
                    "seeded server-claude failover pool from agent accounts"
                );
            }
        }
        self.reload_live_pools().await
    }

    /// Reloads all stored pools from SQLite into [`LivePools`], preserving active cooldowns.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading pools fails.
    pub async fn reload_live_pools(&self) -> Result<(), DbError> {
        let stored = self.parts.pools.all().await?;
        let policies: Vec<PoolPolicy> = stored.into_iter().map(|s| s.policy).collect();
        self.parts.live_pools.sync_all(&policies);
        Ok(())
    }

    /// Returns all configured pools enriched with live availability and quota state, plus any
    /// unreachable runners (`GET /api/pools`).
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::Database`] when SQLite queries fail.
    pub async fn list(&self) -> Result<PoolsPage, PoolServiceError> {
        let stored = self.parts.pools.all().await?;
        let policies: Vec<PoolPolicy> = stored.iter().map(|s| s.policy.clone()).collect();
        self.parts.live_pools.sync_all(&policies);

        let (providers_page, usage_rows) =
            tokio::join!(self.parts.providers.page(), self.parts.usage.all(),);
        let usage_rows = usage_rows?;
        let now = self.parts.clock.now();
        let pools = stored
            .iter()
            .map(|entry| self.build_pool_view(entry, &providers_page.instances, &usage_rows, now))
            .collect();
        Ok(PoolsPage {
            pools,
            unreachable: providers_page.unreachable,
        })
    }

    /// Returns a single pool by `id` (`GET /api/pools/{id}`).
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::NotFound`] when `id` does not exist; [`PoolServiceError::Database`]
    /// on storage failure.
    pub async fn get(&self, id: &str) -> Result<PoolView, PoolServiceError> {
        let entry = self
            .parts
            .pools
            .get(id)
            .await?
            .ok_or_else(|| PoolServiceError::NotFound(format!("Pool {id} was not found.")))?;
        self.parts.live_pools.upsert_policy(&entry.policy);
        let (providers_page, usage_rows) =
            tokio::join!(self.parts.providers.page(), self.parts.usage.all(),);
        let usage_rows = usage_rows?;
        Ok(self.build_pool_view(
            &entry,
            &providers_page.instances,
            &usage_rows,
            self.parts.clock.now(),
        ))
    }

    /// Creates a new failover pool (`POST /api/pools`), persists it, updates [`LivePools`],
    /// synchronizes runner member policy fields, and logs an audit entry.
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::Validation`] (400), [`PoolServiceError::Conflict`] (409),
    /// [`PoolServiceError::NotFound`] (404 when a member instance is missing), or
    /// [`PoolServiceError::Database`].
    pub async fn create(&self, write: &PoolWrite) -> Result<PoolView, PoolServiceError> {
        let label = clean_label(&write.label)?;
        let pool_id = match write.id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => PoolId::new(raw)
                .map_err(|error| PoolServiceError::Validation(format!("{error}.")))?,
            None => slug_pool_id(&label)?,
        };
        if self.parts.pools.get(pool_id.as_str()).await?.is_some() {
            return Err(PoolServiceError::Conflict(format!(
                "Pool {} already exists.",
                pool_id.as_str()
            )));
        }

        let policy = self
            .validate_and_build_policy(pool_id, &label, write)
            .await?;
        let now = self.parts.clock.now();
        let stored = self.parts.pools.upsert(&policy, now).await?;
        self.parts.live_pools.upsert_policy(&stored.policy);
        self.sync_runner_members(&stored.policy).await;

        let audit = format!(
            "Created failover pool \"{}\" ({}, {} members)",
            stored.policy.label,
            stored.policy.id,
            stored.policy.members.len()
        );
        tracing::info!(
            pool = %stored.policy.id,
            family = %stored.policy.continuation_family,
            members = stored.policy.members.len(),
            "created failover pool"
        );
        self.parts.log.add(audit, now).await?;

        let (providers_page, usage_rows) =
            tokio::join!(self.parts.providers.page(), self.parts.usage.all(),);
        let usage_rows = usage_rows?;
        Ok(self.build_pool_view(
            &stored,
            &providers_page.instances,
            &usage_rows,
            self.parts.clock.now(),
        ))
    }

    /// Updates an existing failover pool (`PUT /api/pools/{id}`), preserving active cooldowns,
    /// synchronizing runner member policy fields, and logging an audit entry.
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::NotFound`] (404 when pool or member instance is missing),
    /// [`PoolServiceError::Validation`] (400), or [`PoolServiceError::Database`].
    pub async fn update(&self, id: &str, write: &PoolWrite) -> Result<PoolView, PoolServiceError> {
        let existing = self
            .parts
            .pools
            .get(id)
            .await?
            .ok_or_else(|| PoolServiceError::NotFound(format!("Pool {id} was not found.")))?;
        if let Some(body_id) = write.id.as_deref().map(str::trim).filter(|s| !s.is_empty())
            && body_id != id
        {
            return Err(PoolServiceError::Validation(format!(
                "Pool id `{body_id}` does not match route id `{id}`."
            )));
        }
        let label = clean_label(&write.label)?;
        let policy = self
            .validate_and_build_policy(existing.policy.id, &label, write)
            .await?;
        let now = self.parts.clock.now();
        let stored = self.parts.pools.upsert(&policy, now).await?;
        self.parts.live_pools.upsert_policy(&stored.policy);
        self.sync_runner_members(&stored.policy).await;

        let audit = format!(
            "Updated failover pool \"{}\" ({}, {} members)",
            stored.policy.label,
            stored.policy.id,
            stored.policy.members.len()
        );
        tracing::info!(
            pool = %stored.policy.id,
            family = %stored.policy.continuation_family,
            members = stored.policy.members.len(),
            "updated failover pool"
        );
        self.parts.log.add(audit, now).await?;

        let (providers_page, usage_rows) =
            tokio::join!(self.parts.providers.page(), self.parts.usage.all(),);
        let usage_rows = usage_rows?;
        Ok(self.build_pool_view(
            &stored,
            &providers_page.instances,
            &usage_rows,
            self.parts.clock.now(),
        ))
    }

    /// Deletes a failover pool (`DELETE /api/pools/{id}`) and logs an audit entry.
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::NotFound`] (404) when `id` does not exist, or
    /// [`PoolServiceError::Database`].
    pub async fn delete(&self, id: &str) -> Result<(), PoolServiceError> {
        let deleted = self.parts.pools.delete(id).await?;
        if !deleted {
            return Err(PoolServiceError::NotFound(format!(
                "Pool {id} was not found."
            )));
        }
        self.parts.live_pools.remove(id);
        let now = self.parts.clock.now();
        tracing::info!(pool = %id, "deleted failover pool");
        self.parts
            .log
            .add(format!("Deleted failover pool {id}"), now)
            .await?;
        Ok(())
    }

    /// Appends a structured failover or manual reset event to `failover_events`.
    ///
    /// # Errors
    ///
    /// [`DbError`] when persisting the event fails.
    pub async fn record_failover(&self, event: FailoverEvent) -> Result<FailoverEvent, DbError> {
        self.parts.failover_events.record(&event).await
    }

    /// Returns filtered, paginated failover history (`GET /api/pools/failover-history`) with
    /// resolved `fromLabel` and `toLabel` strings.
    ///
    /// # Errors
    ///
    /// [`PoolServiceError::Database`] when querying history fails.
    pub async fn history(
        &self,
        query: &FailoverHistoryQuery,
    ) -> Result<FailoverHistoryPage, PoolServiceError> {
        let db_query = FailoverQuery {
            pool_id: query.pool.clone(),
            instance: query.instance.clone(),
            device: query.device.clone(),
            room_id: query.room.map(|r| RoomId::new(r.get())),
            limit: u64::from(query.limit.unwrap_or(0)),
            before_id: query.before,
        };
        let (events_res, providers_page) = tokio::join!(
            self.parts.failover_events.query(&db_query),
            self.parts.providers.page(),
        );
        let (events, has_more) = events_res?;
        let labels = label_index(&providers_page.instances);
        let views = events
            .into_iter()
            .map(|event| {
                let from_label = resolve_label(&labels, &event.device, &event.from_instance);
                let to_label = event
                    .to_instance
                    .as_deref()
                    .and_then(|to| resolve_label(&labels, &event.device, to));
                FailoverEventView {
                    id: event.id,
                    at: timestamp_to_api(event.at),
                    pool_id: event.pool_id,
                    continuation_family: event.continuation_family,
                    driver: ProviderDriver::from(event.driver.as_str()),
                    device: event.device,
                    room_id: event.room_id.map(room_to_api),
                    session_id: event.session_id,
                    from_instance: event.from_instance,
                    from_label,
                    to_instance: event.to_instance,
                    to_label,
                    reason: event.reason,
                    outcome: api_outcome(event.outcome),
                    detail: event.detail,
                    resume_at: event.resume_at.map(timestamp_to_api),
                }
            })
            .collect();
        Ok(FailoverHistoryPage {
            events: views,
            has_more,
        })
    }

    /// Builds composer picker pool summaries for all configured enabled pools.
    ///
    /// # Errors
    ///
    /// [`DbError`] when reading stored pools fails.
    pub async fn picker_pools(&self) -> Result<Vec<PickerPool>, DbError> {
        let stored = self.parts.pools.all().await?;
        let policies: Vec<PoolPolicy> = stored.iter().map(|s| s.policy.clone()).collect();
        self.parts.live_pools.sync_all(&policies);
        let now = self.parts.clock.now();

        Ok(stored
            .into_iter()
            .filter(|entry| entry.policy.enabled)
            .map(|entry| {
                let sorted = entry.policy.sorted_members();
                let member_ids: Vec<String> = sorted
                    .iter()
                    .filter(|m| m.enabled)
                    .map(|m| m.instance_id.to_string())
                    .collect();
                let active_instance_id = self
                    .parts
                    .live_pools
                    .with_pool(entry.policy.id.as_str(), |pool| {
                        sorted
                            .iter()
                            .find(|m| {
                                m.enabled && !m.opt_in && pool.can_work(m.instance_id.as_str(), now)
                            })
                            .or_else(|| {
                                sorted.iter().find(|m| {
                                    m.enabled && pool.can_work(m.instance_id.as_str(), now)
                                })
                            })
                            .map(|m| m.instance_id.to_string())
                    })
                    .flatten();
                PickerPool {
                    id: entry.policy.id.to_string(),
                    label: entry.policy.label,
                    driver: ProviderDriver::from(entry.policy.driver.as_str()),
                    continuation_family: entry.policy.continuation_family,
                    device: entry.policy.device,
                    member_ids,
                    active_instance_id,
                }
            })
            .collect())
    }

    async fn validate_and_build_policy(
        &self,
        id: PoolId,
        label: &str,
        write: &PoolWrite,
    ) -> Result<PoolPolicy, PoolServiceError> {
        let family = write.continuation_family.trim().to_owned();
        let cooldown = write.default_cooldown_secs.unwrap_or(DEFAULT_COOLDOWN_SECS);
        if !(MIN_COOLDOWN_SECS..=MAX_COOLDOWN_SECS).contains(&cooldown) {
            return Err(PoolServiceError::Validation(format!(
                "{}.",
                PoolError::CooldownRange
            )));
        }
        let device = write
            .device
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);

        let mut members = Vec::with_capacity(write.members.len());
        for m in &write.members {
            let instance_id = InstanceId::new(m.instance_id.trim())
                .map_err(|error| PoolServiceError::Validation(format!("{error}.")))?;
            let member_device = m.device.trim().to_owned();
            if member_device.is_empty() {
                return Err(PoolServiceError::Validation(
                    "Pool member device cannot be empty.".to_owned(),
                ));
            }
            members.push(PoolMember {
                instance_id,
                device: member_device,
                order: m.order,
                groups: clean_groups(&m.groups),
                groups_only: m.groups_only,
                opt_in: m.opt_in,
                enabled: m.enabled,
            });
        }

        let policy = PoolPolicy {
            id,
            label: label.to_owned(),
            continuation_family: family,
            driver: DriverKind::from(write.driver.as_str()),
            device,
            groups: clean_groups(&write.groups),
            groups_only: write.groups_only,
            enabled: write.enabled,
            default_cooldown_secs: cooldown,
            relink_on_failover: write.relink_on_failover.unwrap_or(true),
            members,
        };

        // Structural validation first (label, empty family, cooldown, duplicates, wrong device)
        // before inspecting live runner inventories so validation errors stay 400.
        policy
            .validate(&[])
            .map_err(|error| PoolServiceError::Validation(format!("{error}.")))?;

        let providers_page = self.parts.providers.page().await;
        let mut records = Vec::with_capacity(policy.members.len());
        for member in &policy.members {
            let Some(inst) = providers_page.instances.iter().find(|inst| {
                inst.device == member.device && inst.id == member.instance_id.as_str()
            }) else {
                return Err(PoolServiceError::NotFound(format!(
                    "Provider instance `{}` on device `{}` was not found.",
                    member.instance_id, member.device
                )));
            };
            if !inst.continuation_family.is_empty()
                && inst.continuation_family != policy.continuation_family
            {
                return Err(PoolServiceError::Validation(format!(
                    "{}.",
                    PoolError::IncompatibleFamily {
                        instance_id: member.instance_id.clone(),
                        expected: policy.continuation_family.clone(),
                        actual: inst.continuation_family.clone(),
                    }
                )));
            }
            records.push((member.device.clone(), record_from_instance(inst)));
        }

        let record_refs: Vec<(String, &ProviderRecord)> = records
            .iter()
            .map(|(dev, rec)| (dev.clone(), rec))
            .collect();
        policy
            .validate(&record_refs)
            .map_err(|error| PoolServiceError::Validation(format!("{error}.")))?;

        Ok(policy)
    }

    async fn sync_runner_members(&self, policy: &PoolPolicy) {
        for member in &policy.members {
            if member.device == SERVER_DEVICE {
                continue;
            }
            let write = ProviderWrite {
                enabled: Some(member.enabled),
                order: Some(member.order),
                groups: Some(member.groups.clone()),
                groups_only: Some(member.groups_only),
                opt_in: Some(member.opt_in),
                ..ProviderWrite::default()
            };
            if let Err(error) = self
                .parts
                .providers
                .write(&member.device, member.instance_id.as_str(), &write)
                .await
            {
                tracing::warn!(
                    pool = %policy.id,
                    device = %member.device,
                    instance = %member.instance_id,
                    %error,
                    "could not sync pool member policy fields to runner"
                );
            }
        }
    }

    fn build_pool_view(
        &self,
        entry: &StoredPool,
        instances: &[ProviderInstance],
        usage_rows: &[AccountUse],
        now: Timestamp,
    ) -> PoolView {
        let policy = &entry.policy;
        let members = policy
            .sorted_members()
            .into_iter()
            .map(|member| {
                let inst = instances
                    .iter()
                    .find(|i| i.device == member.device && i.id == member.instance_id.as_str());
                let pool_limit = self
                    .parts
                    .live_pools
                    .with_pool(policy.id.as_str(), |pool| {
                        pool.limit(member.instance_id.as_str(), now).cloned()
                    })
                    .flatten();
                let usage = freshest_usage(usage_rows, &member.device, member.instance_id.as_str());
                let (five_hour, seven_day) = match usage {
                    Some(row) => (
                        window(row.used5h, row.resets5h, now)
                            .0
                            .or(inst.and_then(|i| i.used_5h)),
                        window(row.used7d, row.resets7d, now)
                            .0
                            .or(inst.and_then(|i| i.used_7d)),
                    ),
                    None => (inst.and_then(|i| i.used_5h), inst.and_then(|i| i.used_7d)),
                };

                let usage_limited_until =
                    usage.and_then(|row| row.limited_until.filter(|_| row.limited(now)));
                let limited_until = pool_limit
                    .as_ref()
                    .map(|l| l.until)
                    .or(usage_limited_until)
                    .map(timestamp_to_api);
                let limited_why = pool_limit
                    .as_ref()
                    .map(|l| l.why.clone())
                    .or_else(|| inst.and_then(|i| i.limited_why.clone()));

                let healthy_auth = inst.is_none_or(|i| {
                    i.enabled && !matches!(i.health.auth, ProviderAuth::Unauthenticated)
                });
                let pool_can_work = self
                    .parts
                    .live_pools
                    .with_pool(policy.id.as_str(), |pool| {
                        pool.can_work(member.instance_id.as_str(), now)
                    })
                    .unwrap_or(true);
                let can_work = member.enabled
                    && pool_can_work
                    && usage_limited_until.is_none()
                    && healthy_auth;

                let label =
                    inst.map_or_else(|| member.instance_id.to_string(), |i| i.label.clone());
                let member_initials = inst.map_or_else(|| initials(&label), |i| i.initials.clone());
                let accent = inst.and_then(|i| i.accent.clone());
                let driver = inst.map_or_else(
                    || ProviderDriver::from(policy.driver.as_str()),
                    |i| i.driver.clone(),
                );

                PoolMemberView {
                    instance_id: member.instance_id.to_string(),
                    device: member.device.clone(),
                    label,
                    initials: member_initials,
                    accent,
                    driver,
                    order: member.order,
                    groups: member.groups.clone(),
                    groups_only: member.groups_only,
                    opt_in: member.opt_in,
                    enabled: member.enabled,
                    can_work,
                    limited_until,
                    limited_why,
                    used_5h: five_hour,
                    used_7d: seven_day,
                }
            })
            .collect();

        PoolView {
            id: policy.id.to_string(),
            label: policy.label.clone(),
            continuation_family: policy.continuation_family.clone(),
            driver: ProviderDriver::from(policy.driver.as_str()),
            device: policy.device.clone(),
            groups: policy.groups.clone(),
            groups_only: policy.groups_only,
            enabled: policy.enabled,
            default_cooldown_secs: policy.default_cooldown_secs,
            relink_on_failover: policy.relink_on_failover,
            members,
            updated_at: timestamp_to_api(entry.updated_at),
        }
    }
}

#[expect(
    clippy::expect_used,
    reason = "constant ASCII identifier `unknown` is always a valid InstanceId"
)]
fn fallback_instance_id() -> InstanceId {
    InstanceId::new("unknown").expect("literal id is valid")
}

/// Maps a [`ProviderInstance`] into a scratch [`ProviderRecord`] whose metadata matches what
/// [`PoolPolicy::validate`] inspects.
fn record_from_instance(inst: &ProviderInstance) -> ProviderRecord {
    let id = InstanceId::new(inst.id.as_str()).unwrap_or_else(|_| fallback_instance_id());
    let driver = DriverKind::from(inst.driver.as_str());
    let mut record = ProviderRecord::new(id, driver.clone(), inst.label.clone());
    record.enabled = inst.enabled;
    record.order = inst.order;
    record.groups.clone_from(&inst.groups);
    record.groups_only = inst.groups_only;
    record.opt_in = inst.opt_in;
    match driver {
        DriverKind::Codex => {
            if let Some(home) = inst.continuation_family.strip_prefix("codex:") {
                record.codex_home = Some(home.to_owned());
            }
        }
        DriverKind::OpenCode => {
            if let Some(url) = inst.continuation_family.strip_prefix("opencode:") {
                record.server_url = Some(url.to_owned());
            }
        }
        _ => {}
    }
    record
}

/// Converts a core [`opensecond_core::providers::continuation::ContinuationOutcome`] to the API enum.
#[must_use]
pub fn api_outcome(
    outcome: opensecond_core::providers::continuation::ContinuationOutcome,
) -> ApiContinuationOutcome {
    ApiContinuationOutcome::from(outcome.as_str())
}

fn clean_label(raw: &str) -> Result<String, PoolServiceError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 60 {
        return Err(PoolServiceError::Validation(format!(
            "{}.",
            PoolError::Label
        )));
    }
    Ok(trimmed.to_owned())
}

fn slug_pool_id(label: &str) -> Result<PoolId, PoolServiceError> {
    let made: String = label
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed: String = made.trim_matches('-').chars().take(64).collect();
    let trimmed = trimmed.trim_end_matches('-');
    PoolId::new(trimmed).map_err(|_| {
        PoolServiceError::Validation(
            "A pool label needs letters or digits so an id can be made.".to_owned(),
        )
    })
}

fn clean_groups(groups: &[String]) -> Vec<String> {
    groups
        .iter()
        .map(|g| g.trim().to_owned())
        .filter(|g| !g.is_empty())
        .collect()
}

/// Finds the freshest usage row matching `(device, instance_id)` or any matching `id` across
/// runners.
#[must_use]
pub fn freshest_usage<'a>(
    rows: &'a [AccountUse],
    device: &str,
    instance_id: &str,
) -> Option<&'a AccountUse> {
    let mut best_exact: Option<&AccountUse> = None;
    let mut best_any: Option<&AccountUse> = None;
    for row in rows {
        if row.id != instance_id {
            continue;
        }
        if row.machine == device {
            if best_exact.is_none_or(|had| had.checked < row.checked) {
                best_exact = Some(row);
            }
        } else if best_any.is_none_or(|had| had.checked < row.checked) {
            best_any = Some(row);
        }
    }
    best_exact.or(best_any)
}

struct LabelIndex {
    by_device: HashMap<(String, String), String>,
    by_id: HashMap<String, String>,
}

fn label_index(instances: &[ProviderInstance]) -> LabelIndex {
    let mut by_device = HashMap::new();
    let mut by_id = HashMap::new();
    for inst in instances {
        by_device.insert((inst.device.clone(), inst.id.clone()), inst.label.clone());
        by_id
            .entry(inst.id.clone())
            .or_insert_with(|| inst.label.clone());
    }
    LabelIndex { by_device, by_id }
}

fn resolve_label(index: &LabelIndex, device: &str, instance_id: &str) -> Option<String> {
    index
        .by_device
        .get(&(device.to_owned(), instance_id.to_owned()))
        .or_else(|| index.by_id.get(instance_id))
        .cloned()
}
