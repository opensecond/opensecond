//! Scoped SQLite persistence over `PluginStoreHandle` (`plugin_briefings_*` tables and
//! `plugin:briefings:*` settings).

use opensecond_plugin_sdk::{
    PluginError, PluginStoreHandle, SignalEvent, SignalUrgency, SqlParam, SqlRow,
};
use serde_json::Value;

use crate::dto::{BriefingsConfigView, BriefingsPrepView, BriefingsRunView, BriefingsSignalView};

/// Default context token ceiling when no scoped setting overrides it.
pub(crate) const DEFAULT_CONTEXT_TOKEN_BUDGET: u32 = 420;
const MIN_CONTEXT_TOKEN_BUDGET: u32 = 64;
const MAX_CONTEXT_TOKEN_BUDGET: u32 = 1200;

const KEY_MEETING_PREP_ENABLED: &str = "meetingPrepEnabled";
const KEY_NIGHTLY_REVIEW_ENABLED: &str = "nightlyReviewEnabled";
const KEY_REPORT_DIGEST_ENABLED: &str = "reportDigestEnabled";
const KEY_CONTEXT_TOKEN_BUDGET: &str = "contextTokenBudget";
const KEY_LAST_NIGHTLY_RUN_DAY: &str = "lastNightlyRunDay";

/// Persistent store adapter over `PluginStoreHandle` scoped strictly to `plugin_briefings_*`.
#[derive(Clone, Debug)]
pub(crate) struct BriefingsPersistence {
    store: PluginStoreHandle,
}

impl BriefingsPersistence {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn meeting_prep_enabled_override(&self) -> Result<Option<bool>, PluginError> {
        self.store
            .get_setting_as::<bool>(KEY_MEETING_PREP_ENABLED)
            .await
    }

    pub(crate) async fn set_meeting_prep_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_MEETING_PREP_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn nightly_review_enabled_override(
        &self,
    ) -> Result<Option<bool>, PluginError> {
        self.store
            .get_setting_as::<bool>(KEY_NIGHTLY_REVIEW_ENABLED)
            .await
    }

    pub(crate) async fn set_nightly_review_enabled(
        &self,
        enabled: bool,
    ) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_NIGHTLY_REVIEW_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_report_digest_enabled(&self, enabled: bool) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_REPORT_DIGEST_ENABLED, &enabled)
            .await
    }

    pub(crate) async fn set_context_token_budget(&self, budget: u32) -> Result<(), PluginError> {
        let bounded = budget.clamp(MIN_CONTEXT_TOKEN_BUDGET, MAX_CONTEXT_TOKEN_BUDGET);
        self.store
            .set_setting_as(KEY_CONTEXT_TOKEN_BUDGET, &bounded)
            .await
    }

    pub(crate) async fn set_last_nightly_run_day(&self, day: &str) -> Result<(), PluginError> {
        self.store
            .set_setting_as(KEY_LAST_NIGHTLY_RUN_DAY, &day)
            .await
    }

    pub(crate) async fn load_config(&self) -> Result<BriefingsConfigView, PluginError> {
        let meeting_prep_enabled = self
            .store
            .get_setting_as::<bool>(KEY_MEETING_PREP_ENABLED)
            .await?
            .unwrap_or(true);
        let nightly_review_enabled = self
            .store
            .get_setting_as::<bool>(KEY_NIGHTLY_REVIEW_ENABLED)
            .await?
            .unwrap_or(true);
        let report_digest_enabled = self
            .store
            .get_setting_as::<bool>(KEY_REPORT_DIGEST_ENABLED)
            .await?
            .unwrap_or(true);
        let context_token_budget = self
            .store
            .get_setting_as::<u32>(KEY_CONTEXT_TOKEN_BUDGET)
            .await?
            .unwrap_or(DEFAULT_CONTEXT_TOKEN_BUDGET)
            .clamp(MIN_CONTEXT_TOKEN_BUDGET, MAX_CONTEXT_TOKEN_BUDGET);
        let last_nightly_run_day = self
            .store
            .get_setting_as::<String>(KEY_LAST_NIGHTLY_RUN_DAY)
            .await?;

        Ok(BriefingsConfigView {
            meeting_prep_enabled,
            nightly_review_enabled,
            report_digest_enabled,
            context_token_budget,
            last_nightly_run_day,
        })
    }

    pub(crate) async fn upsert_prep(&self, prep: &BriefingsPrepView) -> Result<(), PluginError> {
        let people = prep.people_count.map(i64::from);
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_briefings_preps \
                 (dedup_key, meeting_title, meeting_start, local_time, location, people_count, task_id, status, brief_text, created_at_secs, updated_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(prep.dedup_key.clone()),
                    SqlParam::Text(prep.meeting_title.clone()),
                    SqlParam::Text(prep.meeting_start.clone()),
                    SqlParam::Text(prep.local_time.clone()),
                    prep.location.clone().into(),
                    people.into(),
                    prep.task_id.into(),
                    SqlParam::Text(prep.status.clone()),
                    SqlParam::Text(prep.brief_text.clone()),
                    SqlParam::Integer(prep.created_at),
                    SqlParam::Integer(prep.updated_at),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn get_prep(
        &self,
        dedup_key: &str,
    ) -> Result<Option<BriefingsPrepView>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT dedup_key, meeting_title, meeting_start, local_time, location, people_count, task_id, status, brief_text, created_at_secs, updated_at_secs \
                 FROM plugin_briefings_preps WHERE dedup_key = ? LIMIT 1",
                vec![SqlParam::Text(dedup_key.to_owned())],
            )
            .await?;
        rows.into_iter().next().map(|r| decode_prep(&r)).transpose()
    }

    pub(crate) async fn delete_prep(&self, dedup_key: &str) -> Result<u64, PluginError> {
        self.store
            .execute(
                "DELETE FROM plugin_briefings_preps WHERE dedup_key = ?",
                vec![SqlParam::Text(dedup_key.to_owned())],
            )
            .await
    }

    pub(crate) async fn list_preps(
        &self,
        status_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BriefingsPrepView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = if let Some(status) = status_filter {
            self.store
                .query(
                    "SELECT dedup_key, meeting_title, meeting_start, local_time, location, people_count, task_id, status, brief_text, created_at_secs, updated_at_secs \
                     FROM plugin_briefings_preps \
                     WHERE status = ? \
                     ORDER BY updated_at_secs DESC, dedup_key ASC \
                     LIMIT ?",
                    vec![SqlParam::Text(status.to_owned()), SqlParam::Integer(capped)],
                )
                .await?
        } else {
            self.store
                .query(
                    "SELECT dedup_key, meeting_title, meeting_start, local_time, location, people_count, task_id, status, brief_text, created_at_secs, updated_at_secs \
                     FROM plugin_briefings_preps \
                     ORDER BY updated_at_secs DESC, dedup_key ASC \
                     LIMIT ?",
                    vec![SqlParam::Integer(capped)],
                )
                .await?
        };
        rows.iter().map(decode_prep).collect()
    }

    pub(crate) async fn count_preps(
        &self,
        status_filter: Option<&str>,
    ) -> Result<usize, PluginError> {
        let rows = if let Some(status) = status_filter {
            self.store
                .query(
                    "SELECT COUNT(*) AS cnt FROM plugin_briefings_preps WHERE status = ?",
                    vec![SqlParam::Text(status.to_owned())],
                )
                .await?
        } else {
            self.store
                .query(
                    "SELECT COUNT(*) AS cnt FROM plugin_briefings_preps",
                    Vec::new(),
                )
                .await?
        };
        let cnt = rows
            .first()
            .and_then(|r| r.get("cnt"))
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0);
        Ok(usize::try_from(cnt).unwrap_or(0))
    }

    pub(crate) async fn update_prep_status_by_task(
        &self,
        task_id: i64,
        status: &str,
        updated_at_secs: i64,
    ) -> Result<u64, PluginError> {
        self.store
            .execute(
                "UPDATE plugin_briefings_preps \
                 SET status = ?, updated_at_secs = ? \
                 WHERE task_id = ?",
                vec![
                    SqlParam::Text(status.to_owned()),
                    SqlParam::Integer(updated_at_secs),
                    SqlParam::Integer(task_id),
                ],
            )
            .await
    }

    pub(crate) async fn save_run(
        &self,
        run: &BriefingsRunView,
        metadata: &Value,
    ) -> Result<(), PluginError> {
        let metadata_json = serde_json::to_string(metadata).map_err(|err| {
            PluginError::Storage(format!("failed serializing briefings run metadata: {err}"))
        })?;
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_briefings_runs \
                 (run_id, kind, status, title, summary, room_id, task_id, include_in_context, metadata_json, created_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(run.run_id.clone()),
                    SqlParam::Text(run.kind.clone()),
                    SqlParam::Text(run.status.clone()),
                    SqlParam::Text(run.title.clone()),
                    SqlParam::Text(run.summary.clone()),
                    run.room_id.into(),
                    run.task_id.into(),
                    SqlParam::Integer(i64::from(run.include_in_context)),
                    SqlParam::Text(metadata_json),
                    SqlParam::Integer(run.created_at),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn list_runs(
        &self,
        kind_filter: Option<&str>,
        limit: usize,
    ) -> Result<Vec<BriefingsRunView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(100);
        let rows = if let Some(kind) = kind_filter {
            self.store
                .query(
                    "SELECT run_id, kind, status, title, summary, room_id, task_id, include_in_context, created_at_secs \
                     FROM plugin_briefings_runs \
                     WHERE kind = ? \
                     ORDER BY created_at_secs DESC, run_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Text(kind.to_owned()), SqlParam::Integer(capped)],
                )
                .await?
        } else {
            self.store
                .query(
                    "SELECT run_id, kind, status, title, summary, room_id, task_id, include_in_context, created_at_secs \
                     FROM plugin_briefings_runs \
                     ORDER BY created_at_secs DESC, run_id DESC \
                     LIMIT ?",
                    vec![SqlParam::Integer(capped)],
                )
                .await?
        };
        rows.iter().map(decode_run).collect()
    }

    pub(crate) async fn list_context_runs(
        &self,
        limit: usize,
    ) -> Result<Vec<BriefingsRunView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(10);
        let rows = self
            .store
            .query(
                "SELECT run_id, kind, status, title, summary, room_id, task_id, include_in_context, created_at_secs \
                 FROM plugin_briefings_runs \
                 WHERE include_in_context = 1 \
                 ORDER BY created_at_secs DESC, run_id DESC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_run).collect()
    }

    pub(crate) async fn record_signal(
        &self,
        signal: &SignalEvent,
        classified_as: &str,
        received_at_secs: i64,
    ) -> Result<(), PluginError> {
        let urgency = match signal.urgency {
            SignalUrgency::Low => "low",
            SignalUrgency::Normal => "normal",
            SignalUrgency::High => "high",
            SignalUrgency::Critical => "critical",
        };
        self.store
            .execute(
                "INSERT OR REPLACE INTO plugin_briefings_signals \
                 (signal_id, source, kind, room_id, urgency, summary, classified_as, received_at_secs) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(signal.id.clone()),
                    SqlParam::Text(signal.source.clone()),
                    SqlParam::Text(signal.kind.clone()),
                    signal.room.map(opensecond_core::RoomId::get).into(),
                    SqlParam::Text(urgency.to_owned()),
                    SqlParam::Text(signal.summary.clone()),
                    SqlParam::Text(classified_as.to_owned()),
                    SqlParam::Integer(received_at_secs),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn list_signals(
        &self,
        limit: usize,
    ) -> Result<Vec<BriefingsSignalView>, PluginError> {
        let capped = i64::try_from(limit.max(1)).unwrap_or(20);
        let rows = self
            .store
            .query(
                "SELECT signal_id, source, kind, room_id, urgency, summary, classified_as, received_at_secs \
                 FROM plugin_briefings_signals \
                 ORDER BY received_at_secs DESC, signal_id ASC \
                 LIMIT ?",
                vec![SqlParam::Integer(capped)],
            )
            .await?;
        rows.iter().map(decode_signal).collect()
    }
}

fn decode_prep(row: &SqlRow) -> Result<BriefingsPrepView, PluginError> {
    Ok(BriefingsPrepView {
        dedup_key: row_str(row, "dedup_key")?,
        meeting_title: row_str(row, "meeting_title")?,
        meeting_start: row_str(row, "meeting_start")?,
        local_time: row_str(row, "local_time")?,
        location: row_opt_str(row, "location"),
        people_count: row_opt_i64(row, "people_count").and_then(|v| u32::try_from(v).ok()),
        task_id: row_opt_i64(row, "task_id"),
        status: row_str(row, "status")?,
        brief_text: row_str(row, "brief_text")?,
        created_at: row_i64(row, "created_at_secs"),
        updated_at: row_i64(row, "updated_at_secs"),
    })
}

fn decode_run(row: &SqlRow) -> Result<BriefingsRunView, PluginError> {
    Ok(BriefingsRunView {
        run_id: row_str(row, "run_id")?,
        kind: row_str(row, "kind")?,
        status: row_str(row, "status")?,
        title: row_str(row, "title")?,
        summary: row_str(row, "summary")?,
        room_id: row_opt_i64(row, "room_id"),
        task_id: row_opt_i64(row, "task_id"),
        include_in_context: row_i64(row, "include_in_context") != 0,
        created_at: row_i64(row, "created_at_secs"),
    })
}

fn decode_signal(row: &SqlRow) -> Result<BriefingsSignalView, PluginError> {
    Ok(BriefingsSignalView {
        signal_id: row_str(row, "signal_id")?,
        source: row_str(row, "source")?,
        kind: row_str(row, "kind")?,
        room_id: row_opt_i64(row, "room_id"),
        urgency: row_str(row, "urgency")?,
        summary: row_str(row, "summary")?,
        classified_as: row_str(row, "classified_as")?,
        received_at: row_i64(row, "received_at_secs"),
    })
}

fn row_str(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    match row.get(key) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(other) => Err(PluginError::Storage(format!(
            "expected string column '{key}', got {other}"
        ))),
        None => Err(PluginError::Storage(format!(
            "missing column '{key}' in briefings store row"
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
