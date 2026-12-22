//! Persisted onboarding plugin overrides and lifecycle milestones in `plugin_onboarding_state`.

use std::collections::BTreeMap;

use opensecond_api::onboarding::OnboardingStepId;
use opensecond_api::time::Timestamp as ApiTimestamp;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow, timestamp_to_api};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const SINGLETON_ROW_ID: i64 = 1;

/// User-applied step override stored independently of live workspace readiness.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum StepOverride {
    Ack,
    Skip,
}

/// Persisted singleton state from `plugin_onboarding_state`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct StoredOnboardingState {
    pub step_overrides: BTreeMap<OnboardingStepId, StepOverride>,
    pub dismissed_at: Option<ApiTimestamp>,
    pub completed_at: Option<ApiTimestamp>,
    pub first_chat_seeded_at: Option<ApiTimestamp>,
    pub how_tasks_work_shown_at: Option<ApiTimestamp>,
}

/// SQLite-backed store wrapping `plugin_onboarding_state` via `PluginStoreHandle`.
#[derive(Clone, Debug)]
pub(crate) struct OnboardingStore {
    handle: PluginStoreHandle,
}

impl OnboardingStore {
    pub(crate) const fn new(handle: PluginStoreHandle) -> Self {
        Self { handle }
    }

    pub(crate) async fn load(&self) -> Result<StoredOnboardingState, PluginError> {
        let rows = self
            .handle
            .query(
                "SELECT step_overrides_json, dismissed_at, completed_at, \
                 first_chat_seeded_at, how_tasks_work_shown_at \
                 FROM plugin_onboarding_state WHERE id = ?",
                vec![SqlParam::Integer(SINGLETON_ROW_ID)],
            )
            .await?;
        let Some(row) = rows.into_iter().next() else {
            return Ok(StoredOnboardingState::default());
        };
        parse_row(&row)
    }

    pub(crate) async fn save(
        &self,
        state: &StoredOnboardingState,
        now: jiff::Timestamp,
    ) -> Result<(), PluginError> {
        let overrides_json = serde_json::to_string(&state.step_overrides)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let now_str = timestamp_to_api(now).as_str().to_owned();
        self.handle
            .execute(
                "INSERT OR REPLACE INTO plugin_onboarding_state (
                    id, step_overrides_json, dismissed_at, completed_at,
                    first_chat_seeded_at, how_tasks_work_shown_at, updated_at
                 ) VALUES (?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Integer(SINGLETON_ROW_ID),
                    SqlParam::Text(overrides_json),
                    optional_timestamp(state.dismissed_at.as_ref()),
                    optional_timestamp(state.completed_at.as_ref()),
                    optional_timestamp(state.first_chat_seeded_at.as_ref()),
                    optional_timestamp(state.how_tasks_work_shown_at.as_ref()),
                    SqlParam::Text(now_str),
                ],
            )
            .await?;
        Ok(())
    }
}

fn optional_timestamp(ts: Option<&ApiTimestamp>) -> SqlParam {
    ts.map_or(SqlParam::Null, |value| {
        SqlParam::Text(value.as_str().to_owned())
    })
}

fn optional_text(row: &SqlRow, key: &str) -> Option<ApiTimestamp> {
    row.get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(ApiTimestamp::new)
}

fn parse_row(row: &SqlRow) -> Result<StoredOnboardingState, PluginError> {
    let raw_overrides = row
        .get("step_overrides_json")
        .and_then(Value::as_str)
        .unwrap_or("{}");
    let step_overrides: BTreeMap<OnboardingStepId, StepOverride> =
        serde_json::from_str(raw_overrides).map_err(|err| {
            PluginError::Storage(format!("corrupt plugin_onboarding_state overrides: {err}"))
        })?;
    Ok(StoredOnboardingState {
        step_overrides,
        dismissed_at: optional_text(row, "dismissed_at"),
        completed_at: optional_text(row, "completed_at"),
        first_chat_seeded_at: optional_text(row, "first_chat_seeded_at"),
        how_tasks_work_shown_at: optional_text(row, "how_tasks_work_shown_at"),
    })
}
