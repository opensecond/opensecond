//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_dark_*` tables and
//! `plugin:dark:*` settings). Stores ONLY routing/sampling policy — never chat messages.

use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

use crate::dto::{DarkConfigView, DarkPolicyRevisionView};
use crate::orchestration::{
    DEFAULT_LOCAL_MAX_TOKENS, DEFAULT_LOCAL_REPEAT_PENALTY, DEFAULT_LOCAL_TEMPERATURE,
    DEFAULT_LOCAL_TOP_K,
};

const KEY_PREFER_LOCAL: &str = "preferLocal";
const KEY_ALLOW_CLOUD_FALLBACK: &str = "allowCloudFallback";
const KEY_LOCAL_TEMPERATURE: &str = "localTemperature";
const KEY_LOCAL_TOP_K: &str = "localTopK";
const KEY_LOCAL_REPEAT_PENALTY: &str = "localRepeatPenalty";
const KEY_LOCAL_MAX_TOKENS: &str = "localMaxTokens";

const MAX_REVISIONS_KEPT: usize = 50;

/// Persistent store adapter over `PluginStoreHandle` scoped strictly to `plugin_dark_*`.
#[derive(Clone, Debug)]
pub(crate) struct DarkPersistence {
    store: PluginStoreHandle,
}

impl DarkPersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn set_prefer_local(&self, prefer: bool) -> Result<(), PluginError> {
        self.store.set_setting_as(KEY_PREFER_LOCAL, &prefer).await
    }

    pub(crate) async fn set_allow_cloud_fallback(&self, allow: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_ALLOW_CLOUD_FALLBACK, &allow)
            .await
    }

    pub(crate) async fn set_local_temperature(&self, temp: f64) -> Result<(), PluginError> {
        let clamped = temp.clamp(0.0, 2.0);
        self.store
            .set_setting_as(KEY_LOCAL_TEMPERATURE, &clamped)
            .await
    }

    pub(crate) async fn set_local_top_k(&self, top_k: u32) -> Result<(), PluginError> {
        let clamped = top_k.clamp(1, 200);
        self.store.set_setting_as(KEY_LOCAL_TOP_K, &clamped).await
    }

    pub(crate) async fn set_local_repeat_penalty(&self, penalty: f64) -> Result<(), PluginError> {
        let clamped = penalty.clamp(0.5, 2.0);
        self.store
            .set_setting_as(KEY_LOCAL_REPEAT_PENALTY, &clamped)
            .await
    }

    pub(crate) async fn set_local_max_tokens(&self, max_tokens: u32) -> Result<(), PluginError> {
        let clamped = max_tokens.clamp(256, 32_768);
        self.store
            .set_setting_as(KEY_LOCAL_MAX_TOKENS, &clamped)
            .await
    }

    pub(crate) async fn load_config(&self) -> Result<DarkConfigView, PluginError> {
        let prefer_local = self
            .store
            .get_setting_as::<bool>(KEY_PREFER_LOCAL)
            .await?
            .unwrap_or(true);
        let allow_cloud_fallback = self
            .store
            .get_setting_as::<bool>(KEY_ALLOW_CLOUD_FALLBACK)
            .await?
            .unwrap_or(true);
        let local_temperature = self
            .store
            .get_setting_as::<f64>(KEY_LOCAL_TEMPERATURE)
            .await?
            .unwrap_or(DEFAULT_LOCAL_TEMPERATURE)
            .clamp(0.0, 2.0);
        let local_top_k = self
            .store
            .get_setting_as::<u32>(KEY_LOCAL_TOP_K)
            .await?
            .unwrap_or(DEFAULT_LOCAL_TOP_K)
            .clamp(1, 200);
        let local_repeat_penalty = self
            .store
            .get_setting_as::<f64>(KEY_LOCAL_REPEAT_PENALTY)
            .await?
            .unwrap_or(DEFAULT_LOCAL_REPEAT_PENALTY)
            .clamp(0.5, 2.0);
        let local_max_tokens = self
            .store
            .get_setting_as::<u32>(KEY_LOCAL_MAX_TOKENS)
            .await?
            .unwrap_or(DEFAULT_LOCAL_MAX_TOKENS)
            .clamp(256, 32_768);

        Ok(DarkConfigView {
            prefer_local,
            allow_cloud_fallback,
            local_temperature,
            local_top_k,
            local_repeat_penalty,
            local_max_tokens,
        })
    }

    pub(crate) async fn insert_revision(
        &self,
        revision: &DarkPolicyRevisionView,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_dark_policy_revisions \
                 (revision_id, prefer_local, allow_cloud_fallback, local_temperature, local_top_k, \
                  local_repeat_penalty, local_max_tokens, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(revision.revision_id.clone()),
                    SqlParam::from(revision.prefer_local),
                    SqlParam::from(revision.allow_cloud_fallback),
                    SqlParam::Real(revision.local_temperature),
                    SqlParam::Integer(i64::from(revision.local_top_k)),
                    SqlParam::Real(revision.local_repeat_penalty),
                    SqlParam::Integer(i64::from(revision.local_max_tokens)),
                    SqlParam::Integer(revision.updated_at),
                ],
            )
            .await?;
        self.prune_revisions().await
    }

    async fn prune_revisions(&self) -> Result<(), PluginError> {
        let offset = i64::try_from(MAX_REVISIONS_KEPT).unwrap_or(50);
        let stale = self
            .store
            .query(
                "SELECT revision_id FROM plugin_dark_policy_revisions \
                 ORDER BY updated_at_secs DESC, revision_id DESC \
                 LIMIT 25 OFFSET ?",
                vec![SqlParam::Integer(offset)],
            )
            .await?;
        for row in stale {
            if let Ok(id) = row_str(&row, "revision_id") {
                let _ = self
                    .store
                    .execute(
                        "DELETE FROM plugin_dark_policy_revisions WHERE revision_id = ?",
                        vec![SqlParam::Text(id)],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn list_revisions(
        &self,
        limit: usize,
    ) -> Result<Vec<DarkPolicyRevisionView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(50);
        let rows = self
            .store
            .query(
                "SELECT revision_id, prefer_local, allow_cloud_fallback, local_temperature, \
                 local_top_k, local_repeat_penalty, local_max_tokens, updated_at_secs \
                 FROM plugin_dark_policy_revisions \
                 ORDER BY updated_at_secs DESC, revision_id DESC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_revision).collect()
    }

    pub(crate) async fn count_revisions(&self) -> Result<usize, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT COUNT(*) AS cnt FROM plugin_dark_policy_revisions",
                Vec::new(),
            )
            .await?;
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }
}

fn decode_revision(row: &SqlRow) -> Result<DarkPolicyRevisionView, PluginError> {
    let top_k = u32::try_from(row_i64(row, "local_top_k").max(1)).unwrap_or(DEFAULT_LOCAL_TOP_K);
    let max_tokens = u32::try_from(row_i64(row, "local_max_tokens").max(256))
        .unwrap_or(DEFAULT_LOCAL_MAX_TOKENS);
    Ok(DarkPolicyRevisionView {
        revision_id: row_str(row, "revision_id")?,
        prefer_local: row_i64(row, "prefer_local") != 0,
        allow_cloud_fallback: row_i64(row, "allow_cloud_fallback") != 0,
        local_temperature: row_f64(row, "local_temperature", DEFAULT_LOCAL_TEMPERATURE),
        local_top_k: top_k,
        local_repeat_penalty: row_f64(row, "local_repeat_penalty", DEFAULT_LOCAL_REPEAT_PENALTY),
        local_max_tokens: max_tokens,
        updated_at: row_i64(row, "updated_at_secs"),
    })
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in dark store row"
        ))),
    }
}

fn row_i64(row: &SqlRow, key: &str) -> i64 {
    row.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn row_f64(row: &SqlRow, key: &str, default: f64) -> f64 {
    row.get(key).and_then(Value::as_f64).unwrap_or(default)
}
