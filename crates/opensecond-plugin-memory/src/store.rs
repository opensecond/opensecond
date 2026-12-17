//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_memory_*` tables and
//! `plugin:memory:*` settings).

use opensecond_core::memory::forget::Tombstone;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

use crate::cognition::CognitionSnapshot;
use crate::dto::{
    MemoryConfigView, MemoryCueView, MemoryGroundingReceiptView, MemoryObservationView,
    MemoryRevisionReceiptView,
};

/// Default turn-context token ceiling when no scoped setting overrides it.
pub(crate) const DEFAULT_CONTEXT_TOKEN_BUDGET: u32 = 640;
const MIN_CONTEXT_TOKEN_BUDGET: u32 = 64;
const MAX_CONTEXT_TOKEN_BUDGET: u32 = 1200;

const MAX_OBSERVATIONS_KEPT: usize = 200;
const MAX_SNAPSHOTS_KEPT: usize = 30;
const MAX_COGNITION_RECEIPTS_KEPT: usize = 500;

const KEY_TURN_CONTEXT_ENABLED: &str = "turnContextEnabled";
const KEY_AFTER_TURN_LEARNING_ENABLED: &str = "afterTurnLearningEnabled";
const KEY_SIGNAL_OBSERVATION_ENABLED: &str = "signalObservationEnabled";
const KEY_AUTO_MATCH_FACTS: &str = "autoMatchFacts";
const KEY_AUTO_MATCH_EPISODES: &str = "autoMatchEpisodes";
const KEY_CONTEXT_TOKEN_BUDGET: &str = "contextTokenBudget";

/// Persistent store adapter over `PluginStoreHandle` scoped strictly to `plugin_memory_*`.
#[derive(Clone, Debug)]
pub(crate) struct MemoryPersistence {
    store: PluginStoreHandle,
}

impl MemoryPersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn set_turn_context_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_TURN_CONTEXT_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_after_turn_learning_enabled(
        &self,
        enabled: bool,
    ) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_AFTER_TURN_LEARNING_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_signal_observation_enabled(
        &self,
        enabled: bool,
    ) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_SIGNAL_OBSERVATION_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_auto_match_facts(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_AUTO_MATCH_FACTS, &enabled)
            .await
    }

    pub(crate) async fn set_auto_match_episodes(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_AUTO_MATCH_EPISODES, &enabled)
            .await
    }

    pub(crate) async fn set_context_token_budget(&self, budget: u32) -> Result<(), PluginError> {
        let bounded = budget.clamp(MIN_CONTEXT_TOKEN_BUDGET, MAX_CONTEXT_TOKEN_BUDGET);
        self.store
            .set_setting_as(KEY_CONTEXT_TOKEN_BUDGET, &bounded)
            .await
    }

    pub(crate) async fn load_config(&self) -> Result<MemoryConfigView, PluginError> {
        let turn_context_enabled = self
            .store
            .get_setting_as::<bool>(KEY_TURN_CONTEXT_ENABLED)
            .await?
            .unwrap_or(true);
        let after_turn_learning_enabled = self
            .store
            .get_setting_as::<bool>(KEY_AFTER_TURN_LEARNING_ENABLED)
            .await?
            .unwrap_or(true);
        let signal_observation_enabled = self
            .store
            .get_setting_as::<bool>(KEY_SIGNAL_OBSERVATION_ENABLED)
            .await?
            .unwrap_or(true);
        let auto_match_facts = self
            .store
            .get_setting_as::<bool>(KEY_AUTO_MATCH_FACTS)
            .await?
            .unwrap_or(true);
        let auto_match_episodes = self
            .store
            .get_setting_as::<bool>(KEY_AUTO_MATCH_EPISODES)
            .await?
            .unwrap_or(true);
        let context_token_budget = self
            .store
            .get_setting_as::<u32>(KEY_CONTEXT_TOKEN_BUDGET)
            .await?
            .unwrap_or(DEFAULT_CONTEXT_TOKEN_BUDGET)
            .clamp(MIN_CONTEXT_TOKEN_BUDGET, MAX_CONTEXT_TOKEN_BUDGET);

        Ok(MemoryConfigView {
            turn_context_enabled,
            after_turn_learning_enabled,
            signal_observation_enabled,
            auto_match_facts,
            auto_match_episodes,
            context_token_budget,
        })
    }

    pub(crate) async fn upsert_cue(&self, cue: &MemoryCueView) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_cues \
                 (cue_id, title, content, fact_id, room_id, priority, include_in_context, source, created_at_secs, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(cue.cue_id.clone()),
                    SqlParam::Text(cue.title.clone()),
                    SqlParam::Text(cue.content.clone()),
                    cue.fact_id.clone().into(),
                    cue.room_id.into(),
                    SqlParam::Integer(i64::from(cue.priority)),
                    SqlParam::Integer(i64::from(cue.include_in_context)),
                    SqlParam::Text(cue.source.clone()),
                    SqlParam::Integer(cue.created_at),
                    SqlParam::Integer(cue.updated_at),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn get_cue(&self, cue_id: &str) -> Result<Option<MemoryCueView>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT cue_id, title, content, fact_id, room_id, priority, include_in_context, source, created_at_secs, updated_at_secs \
                 FROM plugin_memory_cues WHERE cue_id = ? LIMIT 1",
                vec![SqlParam::Text(cue_id.to_owned())],
            )
            .await?;
        rows.into_iter().next().map(|r| decode_cue(&r)).transpose()
    }

    pub(crate) async fn delete_cue(&self, cue_id: &str) -> Result<u64, PluginError> {
        self.store
            .execute(
                "DELETE FROM plugin_memory_cues WHERE cue_id = ?",
                vec![SqlParam::Text(cue_id.to_owned())],
            )
            .await
    }

    pub(crate) async fn list_cues(&self, limit: usize) -> Result<Vec<MemoryCueView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = self
            .store
            .query(
                "SELECT cue_id, title, content, fact_id, room_id, priority, include_in_context, source, created_at_secs, updated_at_secs \
                 FROM plugin_memory_cues \
                 ORDER BY priority DESC, updated_at_secs DESC, cue_id ASC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_cue).collect()
    }

    /// Removes cues directly linked to `fact_id` or whose text matches `tombstone` (`ADR 0034`).
    pub(crate) async fn delete_cues_matching_forget(
        &self,
        fact_id: &str,
        tombstone: &Tombstone,
    ) -> Result<Vec<String>, PluginError> {
        let cues = self.list_cues(500).await?;
        let mut removed = Vec::new();
        for cue in cues {
            let linked = cue.fact_id.as_deref() == Some(fact_id);
            let matched = tombstone.matches(&format!("{}\n{}", cue.title, cue.content));
            if linked || matched {
                let _ = self.delete_cue(&cue.cue_id).await?;
                removed.push(cue.cue_id);
            }
        }
        Ok(removed)
    }

    /// Removes observations whose summary or metadata matches `tombstone` (`ADR 0034`).
    pub(crate) async fn delete_observations_matching_forget(
        &self,
        tombstone: &Tombstone,
    ) -> Result<u64, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT observation_id, summary, metadata_json FROM plugin_memory_observations \
                 ORDER BY created_at_secs DESC LIMIT 500",
                Vec::new(),
            )
            .await?;
        let mut deleted = 0_u64;
        for row in rows {
            let id = row_str(&row, "observation_id")?;
            let summary = row_str(&row, "summary")?;
            let meta = row_opt_str(&row, "metadata_json").unwrap_or_default();
            if tombstone.matches(&format!("{summary}\n{meta}")) {
                deleted += self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_observations WHERE observation_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(deleted)
    }

    /// Removes cached profile snapshots whose markdown matches `tombstone` (`ADR 0034`).
    pub(crate) async fn delete_profile_snapshots_matching_forget(
        &self,
        tombstone: &Tombstone,
    ) -> Result<u64, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT snapshot_id, profile_markdown FROM plugin_memory_profile_snapshots \
                 ORDER BY created_at_secs DESC LIMIT 100",
                Vec::new(),
            )
            .await?;
        let mut deleted = 0_u64;
        for row in rows {
            let id = row_str(&row, "snapshot_id")?;
            let markdown = row_str(&row, "profile_markdown")?;
            if tombstone.matches(&markdown) {
                deleted += self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_profile_snapshots WHERE snapshot_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(deleted)
    }

    pub(crate) async fn insert_observation(
        &self,
        obs: &MemoryObservationView,
        metadata: &Value,
    ) -> Result<(), PluginError> {
        let metadata_json = serde_json::to_string(metadata).map_err(|err| {
            PluginError::Storage(format!(
                "failed serializing memory observation metadata: {err}"
            ))
        })?;
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_observations \
                 (observation_id, kind, room_id, task_id, summary, metadata_json, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(obs.observation_id.clone()),
                    SqlParam::Text(obs.kind.clone()),
                    obs.room_id.into(),
                    obs.task_id.into(),
                    SqlParam::Text(obs.summary.clone()),
                    SqlParam::Text(metadata_json),
                    SqlParam::Integer(obs.created_at),
                ],
            )
            .await?;
        self.prune_observations().await
    }

    async fn prune_observations(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_OBSERVATIONS_KEPT).unwrap_or(200);
        let stale = self
            .store
            .query(
                "SELECT observation_id FROM plugin_memory_observations \
                 ORDER BY created_at_secs DESC, observation_id DESC \
                 LIMIT 50 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "observation_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_observations WHERE observation_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn list_observations(
        &self,
        kind_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryObservationView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = if let Some(kind) = kind_filter {
            self.store
                .query(
                    "SELECT observation_id, kind, room_id, task_id, summary, created_at_secs \
                     FROM plugin_memory_observations \
                     WHERE kind = ? \
                     ORDER BY created_at_secs DESC, observation_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Text(kind.to_owned()), SqlParam::Integer(capped)],
                )
                .await?
        } else {
            self.store
                .query(
                    "SELECT observation_id, kind, room_id, task_id, summary, created_at_secs \
                     FROM plugin_memory_observations \
                     ORDER BY created_at_secs DESC, observation_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Integer(capped)],
                )
                .await?
        };
        rows.iter().map(decode_observation).collect()
    }

    pub(crate) async fn count_observations(&self) -> Result<usize, PluginError> {
        self.count_query("SELECT COUNT(*) AS cnt FROM plugin_memory_observations")
            .await
    }

    pub(crate) async fn load_cognition_state(
        &self,
    ) -> Result<Option<CognitionSnapshot>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT state_json FROM plugin_memory_cognition_state WHERE id = 1 LIMIT 1",
                Vec::new(),
            )
            .await?;
        let Some(row) = rows.first() else {
            return Ok(None);
        };
        let raw = row_str(row, "state_json")?;
        let snapshot: CognitionSnapshot = serde_json::from_str(&raw).map_err(|err| {
            PluginError::Storage(format!(
                "failed deserializing memory cognition state: {err}"
            ))
        })?;
        Ok(Some(snapshot))
    }

    pub(crate) async fn save_cognition_state(
        &self,
        snapshot: &CognitionSnapshot,
        updated_at_secs: i64,
    ) -> Result<(), PluginError> {
        let state_json = serde_json::to_string(snapshot).map_err(|err| {
            PluginError::Storage(format!("failed serializing memory cognition state: {err}"))
        })?;
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_cognition_state \
                 (id, state_json, updated_at_secs) VALUES (1, ?, ?)",
                vec![
                    SqlParam::Text(state_json),
                    SqlParam::Integer(updated_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn insert_grounding_receipt(
        &self,
        receipt: &MemoryGroundingReceiptView,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_grounding_receipts \
                 (receipt_id, fact_id, claim_id, entity_id, slot_key, speaker, source_ref, \
                  authority, polarity, grounding_status, confidence, value, decision_id, at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(receipt.receipt_id.clone()),
                    receipt.fact_id.clone().into(),
                    SqlParam::Text(receipt.claim_id.clone()),
                    SqlParam::Text(receipt.entity_id.clone()),
                    SqlParam::Text(receipt.slot_key.clone()),
                    SqlParam::Text(receipt.speaker.clone()),
                    SqlParam::Text(receipt.source_ref.clone()),
                    SqlParam::Text(receipt.authority.clone()),
                    SqlParam::Text(receipt.polarity.clone()),
                    SqlParam::Text(receipt.grounding_status.clone()),
                    SqlParam::Real(receipt.confidence),
                    SqlParam::Text(receipt.value.clone()),
                    receipt.decision_id.clone().into(),
                    SqlParam::Integer(receipt.at),
                ],
            )
            .await?;
        self.prune_cognition_receipts("plugin_memory_grounding_receipts")
            .await
    }

    pub(crate) async fn list_grounding_receipts(
        &self,
        fact_id: Option<&str>,
        status: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryGroundingReceiptView>, PluginError> {
        let capped = i64::try_from(limit.clamp(1, 500)).unwrap_or(50);
        let mut conditions = Vec::new();
        let mut params = Vec::new();
        if let Some(fid) = fact_id {
            conditions.push("fact_id = ?");
            params.push(SqlParam::Text(fid.to_owned()));
        }
        if let Some(st) = status {
            conditions.push("grounding_status = ?");
            params.push(SqlParam::Text(st.to_owned()));
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        params.push(SqlParam::Integer(capped));
        let sql = format!(
            "SELECT receipt_id, fact_id, claim_id, entity_id, slot_key, speaker, source_ref, \
             authority, polarity, grounding_status, confidence, value, decision_id, at_secs \
             FROM plugin_memory_grounding_receipts{where_clause} \
             ORDER BY at_secs DESC, receipt_id DESC LIMIT ?"
        );
        let rows = self.store.query(&sql, params).await?;
        rows.iter().map(decode_grounding_receipt).collect()
    }

    pub(crate) async fn count_grounding_receipts(&self) -> Result<usize, PluginError> {
        self.count_query("SELECT COUNT(*) AS cnt FROM plugin_memory_grounding_receipts")
            .await
    }

    pub(crate) async fn insert_revision_receipt(
        &self,
        receipt: &MemoryRevisionReceiptView,
    ) -> Result<(), PluginError> {
        let superseded_ids_json =
            serde_json::to_string(&receipt.superseded_ids).map_err(|err| {
                PluginError::Storage(format!("failed serializing revision superseded_ids: {err}"))
            })?;
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_revision_receipts \
                 (receipt_id, fact_id, claim_id, slot_key, outcome, authority, speaker, source_ref, \
                  superseded_by, superseded_ids_json, incumbent_id, conflict_id, reason, at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(receipt.receipt_id.clone()),
                    receipt.fact_id.clone().into(),
                    SqlParam::Text(receipt.claim_id.clone()),
                    SqlParam::Text(receipt.slot_key.clone()),
                    SqlParam::Text(receipt.outcome.clone()),
                    SqlParam::Text(receipt.authority.clone()),
                    SqlParam::Text(receipt.speaker.clone()),
                    SqlParam::Text(receipt.source_ref.clone()),
                    receipt.superseded_by.clone().into(),
                    SqlParam::Text(superseded_ids_json),
                    receipt.incumbent_id.clone().into(),
                    receipt.conflict_id.clone().into(),
                    SqlParam::Text(receipt.reason.clone()),
                    SqlParam::Integer(receipt.at),
                ],
            )
            .await?;
        self.prune_cognition_receipts("plugin_memory_revision_receipts")
            .await
    }

    pub(crate) async fn list_revision_receipts(
        &self,
        fact_id: Option<&str>,
        outcome: Option<&str>,
        limit: usize,
    ) -> Result<Vec<MemoryRevisionReceiptView>, PluginError> {
        let capped = i64::try_from(limit.clamp(1, 500)).unwrap_or(50);
        let mut conditions = Vec::new();
        let mut params = Vec::new();
        if let Some(fid) = fact_id {
            conditions.push("fact_id = ?");
            params.push(SqlParam::Text(fid.to_owned()));
        }
        if let Some(oc) = outcome {
            conditions.push("outcome = ?");
            params.push(SqlParam::Text(oc.to_owned()));
        }
        let where_clause = if conditions.is_empty() {
            String::new()
        } else {
            format!(" WHERE {}", conditions.join(" AND "))
        };
        params.push(SqlParam::Integer(capped));
        let sql = format!(
            "SELECT receipt_id, fact_id, claim_id, slot_key, outcome, authority, speaker, source_ref, \
             superseded_by, superseded_ids_json, incumbent_id, conflict_id, reason, at_secs \
             FROM plugin_memory_revision_receipts{where_clause} \
             ORDER BY at_secs DESC, receipt_id DESC LIMIT ?"
        );
        let rows = self.store.query(&sql, params).await?;
        rows.iter().map(decode_revision_receipt).collect()
    }

    pub(crate) async fn count_revision_receipts(&self) -> Result<usize, PluginError> {
        self.count_query("SELECT COUNT(*) AS cnt FROM plugin_memory_revision_receipts")
            .await
    }

    pub(crate) async fn count_rejected_by_entrenchment(&self) -> Result<usize, PluginError> {
        self.count_query(
            "SELECT COUNT(*) AS cnt FROM plugin_memory_revision_receipts \
             WHERE outcome = 'rejected_by_entrenchment'",
        )
        .await
    }

    /// Removes grounding receipts directly linked to `fact_id` or whose text matches `tombstone`
    /// (`ADR 0034` forget-everywhere).
    pub(crate) async fn delete_grounding_receipts_matching_forget(
        &self,
        fact_id: &str,
        tombstone: &Tombstone,
    ) -> Result<u64, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT receipt_id, fact_id, slot_key, source_ref, value \
                 FROM plugin_memory_grounding_receipts ORDER BY at_secs DESC LIMIT 500",
                Vec::new(),
            )
            .await?;
        let mut deleted = 0_u64;
        for row in rows {
            let id = row_str(&row, "receipt_id")?;
            let linked = row_opt_str(&row, "fact_id").as_deref() == Some(fact_id);
            let matched = if linked {
                true
            } else {
                let text = format!(
                    "{}\n{}\n{}",
                    row_str(&row, "slot_key").unwrap_or_default(),
                    row_str(&row, "source_ref").unwrap_or_default(),
                    row_str(&row, "value").unwrap_or_default(),
                );
                tombstone.matches(&text)
            };
            if matched {
                deleted += self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_grounding_receipts WHERE receipt_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(deleted)
    }

    /// Removes revision receipts directly linked to `fact_id` or whose text matches `tombstone`
    /// (`ADR 0034` forget-everywhere).
    pub(crate) async fn delete_revision_receipts_matching_forget(
        &self,
        fact_id: &str,
        tombstone: &Tombstone,
    ) -> Result<u64, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT receipt_id, fact_id, incumbent_id, superseded_by, source_ref, reason \
                 FROM plugin_memory_revision_receipts ORDER BY at_secs DESC LIMIT 500",
                Vec::new(),
            )
            .await?;
        let mut deleted = 0_u64;
        for row in rows {
            let id = row_str(&row, "receipt_id")?;
            let linked = row_opt_str(&row, "fact_id").as_deref() == Some(fact_id)
                || row_opt_str(&row, "incumbent_id").as_deref() == Some(fact_id)
                || row_opt_str(&row, "superseded_by").as_deref() == Some(fact_id);
            let matched = if linked {
                true
            } else {
                let text = format!(
                    "{}\n{}",
                    row_str(&row, "source_ref").unwrap_or_default(),
                    row_str(&row, "reason").unwrap_or_default(),
                );
                tombstone.matches(&text)
            };
            if matched {
                deleted += self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_revision_receipts WHERE receipt_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(deleted)
    }

    async fn count_query(&self, sql: &str) -> Result<usize, PluginError> {
        let rows = self.store.query(sql, Vec::new()).await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }

    async fn prune_cognition_receipts(&self, table: &str) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_COGNITION_RECEIPTS_KEPT).unwrap_or(500);
        let select_sql = format!(
            "SELECT receipt_id FROM {table} ORDER BY at_secs DESC, receipt_id DESC LIMIT 50 OFFSET ?"
        );
        let stale = self
            .store
            .query(&select_sql, vec![SqlParam::Integer(offset)])
            .await?;
        let delete_sql = format!("DELETE FROM {table} WHERE receipt_id = ?");
        for row in stale {
            if let Ok(id) = row_str(&row, "receipt_id") {
                let _ = self
                    .store
                    .execute(&delete_sql, vec![SqlParam::Text(id)])
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn insert_profile_snapshot(
        &self,
        snapshot_id: &str,
        day: &str,
        fact_count: usize,
        estimated_tokens: usize,
        profile_markdown: &str,
        created_at_secs: i64,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_memory_profile_snapshots \
                 (snapshot_id, day, fact_count, estimated_tokens, profile_markdown, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(snapshot_id.to_owned()),
                    SqlParam::Text(day.to_owned()),
                    SqlParam::Integer(i64::try_from(fact_count).unwrap_or(0)),
                    SqlParam::Integer(i64::try_from(estimated_tokens).unwrap_or(0)),
                    SqlParam::Text(profile_markdown.to_owned()),
                    SqlParam::Integer(created_at_secs),
                ],
            )
            .await?;
        self.prune_snapshots().await
    }

    async fn prune_snapshots(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_SNAPSHOTS_KEPT).unwrap_or(30);
        let stale = self
            .store
            .query(
                "SELECT snapshot_id FROM plugin_memory_profile_snapshots \
                 ORDER BY created_at_secs DESC, snapshot_id DESC \
                 LIMIT 20 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "snapshot_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_memory_profile_snapshots WHERE snapshot_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }
}

fn decode_cue(row: &SqlRow) -> Result<MemoryCueView, PluginError> {
    let prio = i32::try_from(row_i64(row, "priority")).unwrap_or(80);
    Ok(MemoryCueView {
        cue_id: row_str(row, "cue_id")?,
        title: row_str(row, "title")?,
        content: row_str(row, "content")?,
        fact_id: row_opt_str(row, "fact_id"),
        room_id: row_opt_i64(row, "room_id"),
        priority: prio,
        include_in_context: row_i64(row, "include_in_context") != 0,
        source: row_str(row, "source")?,
        created_at: row_i64(row, "created_at_secs"),
        updated_at: row_i64(row, "updated_at_secs"),
    })
}

fn decode_observation(row: &SqlRow) -> Result<MemoryObservationView, PluginError> {
    Ok(MemoryObservationView {
        observation_id: row_str(row, "observation_id")?,
        kind: row_str(row, "kind")?,
        room_id: row_opt_i64(row, "room_id"),
        task_id: row_opt_i64(row, "task_id"),
        summary: row_str(row, "summary")?,
        created_at: row_i64(row, "created_at_secs"),
    })
}

fn decode_grounding_receipt(row: &SqlRow) -> Result<MemoryGroundingReceiptView, PluginError> {
    Ok(MemoryGroundingReceiptView {
        receipt_id: row_str(row, "receipt_id")?,
        fact_id: row_opt_str(row, "fact_id"),
        claim_id: row_str(row, "claim_id")?,
        entity_id: row_str(row, "entity_id")?,
        slot_key: row_str(row, "slot_key")?,
        speaker: row_str(row, "speaker")?,
        source_ref: row_str(row, "source_ref")?,
        authority: row_str(row, "authority")?,
        polarity: row_str(row, "polarity")?,
        grounding_status: row_str(row, "grounding_status")?,
        confidence: row_f64(row, "confidence"),
        value: row_str(row, "value")?,
        decision_id: row_opt_str(row, "decision_id"),
        at: row_i64(row, "at_secs"),
    })
}

fn decode_revision_receipt(row: &SqlRow) -> Result<MemoryRevisionReceiptView, PluginError> {
    let raw_superseded = row_str(row, "superseded_ids_json")?;
    let superseded_ids = serde_json::from_str(&raw_superseded).unwrap_or_default();
    Ok(MemoryRevisionReceiptView {
        receipt_id: row_str(row, "receipt_id")?,
        fact_id: row_opt_str(row, "fact_id"),
        claim_id: row_str(row, "claim_id")?,
        slot_key: row_str(row, "slot_key")?,
        outcome: row_str(row, "outcome")?,
        authority: row_str(row, "authority")?,
        speaker: row_str(row, "speaker")?,
        source_ref: row_str(row, "source_ref")?,
        superseded_by: row_opt_str(row, "superseded_by"),
        superseded_ids,
        incumbent_id: row_opt_str(row, "incumbent_id"),
        conflict_id: row_opt_str(row, "conflict_id"),
        reason: row_str(row, "reason")?,
        at: row_i64(row, "at_secs"),
    })
}

fn row_f64(row: &SqlRow, key: &str) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in memory store row"
        ))),
    }
}

fn row_opt_str(row: &SqlRow, key: &str) -> Option<String> {
    match row.get(key) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

fn row_i64(row: &SqlRow, key: &str) -> i64 {
    row.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn row_opt_i64(row: &SqlRow, key: &str) -> Option<i64> {
    row.get(key).and_then(Value::as_i64)
}
