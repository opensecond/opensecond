//! What the Wake plugin keeps, through its namespaced `PluginStoreHandle`: its configuration
//! and the engine's calibration as typed settings (`plugin:wake:*`), and one receipt per gated
//! batch in `plugin_wake_receipts` (the plugin SDK gives plugins parameterised statements on
//! their own tables only).

use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use opensecond_wake::WakeStoreSnapshot;
use serde_json::Value;

use crate::gate::{GateConfig, GateReceipt, Outcome};

const KEY_CONFIG: &str = "config";
const KEY_ENGINE: &str = "engine";

/// The most receipts one read returns.
pub const MAX_RECEIPTS: u32 = 20_000;

/// A kept receipt, with the outcome of the wake it gated once known.
#[derive(Clone, Debug, PartialEq)]
pub struct ReceiptRow {
    /// The receipt.
    pub receipt: GateReceipt,
    /// The message its wake started as, once posted.
    pub message_id: Option<i64>,
    /// How that turn ended, once it did.
    pub outcome: Option<Outcome>,
    /// Tool uses in that turn.
    pub tool_count: Option<i64>,
}

/// The Wake plugin's storage.
#[derive(Clone, Debug)]
pub struct WakePersistence {
    store: PluginStoreHandle,
}

impl WakePersistence {
    /// Over `store`.
    #[must_use]
    pub const fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    /// The saved configuration, if any.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn load_config(&self) -> Result<Option<GateConfig>, PluginError> {
        self.store.get_setting_as::<GateConfig>(KEY_CONFIG).await
    }

    /// Saves the configuration.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn save_config(&self, config: &GateConfig) -> Result<(), PluginError> {
        self.store.set_setting_as(KEY_CONFIG, config).await
    }

    /// The saved calibration and buckets, if any.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn load_engine(&self) -> Result<Option<WakeStoreSnapshot>, PluginError> {
        self.store
            .get_setting_as::<WakeStoreSnapshot>(KEY_ENGINE)
            .await
    }

    /// Saves the calibration and buckets.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn save_engine(&self, snapshot: &WakeStoreSnapshot) -> Result<(), PluginError> {
        self.store.set_setting_as(KEY_ENGINE, snapshot).await
    }

    /// Keeps `receipt`. A batch decided again before its wake replaces its verdict and math;
    /// a receipt whose wake already started is never changed.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn record(&self, receipt: &GateReceipt) -> Result<(), PluginError> {
        let detail = serde_json::to_string(receipt)
            .map_err(|e| PluginError::Storage(format!("wake receipt: {e}")))?;
        let event_count = i64::try_from(receipt.events.len()).unwrap_or(i64::MAX);
        let changed = self
            .store
            .execute(
                "UPDATE plugin_wake_receipts SET created_at_secs = ?, mode = ?, verdict = ?, \
                 applied = ?, event_count = ?, kinds = ?, benefit = ?, measured_cost = ?, \
                 base_cost = ?, quiet = ?, detail_json = ? \
                 WHERE receipt_id = ? AND message_id IS NULL",
                vec![
                    SqlParam::Integer(receipt.at),
                    SqlParam::Text(receipt.mode.as_str().to_owned()),
                    SqlParam::Text(receipt.verdict.as_str().to_owned()),
                    SqlParam::Text(receipt.applied.as_str().to_owned()),
                    SqlParam::Integer(event_count),
                    SqlParam::Text(receipt.kinds().join(",")),
                    SqlParam::Real(receipt.benefit),
                    SqlParam::Real(receipt.measured_cost),
                    SqlParam::Real(receipt.base_cost),
                    SqlParam::from(receipt.quiet),
                    SqlParam::Text(detail.clone()),
                    SqlParam::Text(receipt.receipt_id.clone()),
                ],
            )
            .await?;
        if changed > 0 {
            return Ok(());
        }
        self.store
            .execute(
                "INSERT OR IGNORE INTO plugin_wake_receipts \
                 (receipt_id, room_id, created_at_secs, mode, verdict, applied, event_count, \
                  kinds, benefit, measured_cost, base_cost, quiet, detail_json) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Text(receipt.receipt_id.clone()),
                    SqlParam::Integer(receipt.room_id),
                    SqlParam::Integer(receipt.at),
                    SqlParam::Text(receipt.mode.as_str().to_owned()),
                    SqlParam::Text(receipt.verdict.as_str().to_owned()),
                    SqlParam::Text(receipt.applied.as_str().to_owned()),
                    SqlParam::Integer(event_count),
                    SqlParam::Text(receipt.kinds().join(",")),
                    SqlParam::Real(receipt.benefit),
                    SqlParam::Real(receipt.measured_cost),
                    SqlParam::Real(receipt.base_cost),
                    SqlParam::from(receipt.quiet),
                    SqlParam::Text(detail),
                ],
            )
            .await?;
        Ok(())
    }

    /// Notes that `receipt_id`'s wake started as `message_id`.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn posted(&self, receipt_id: &str, message_id: i64) -> Result<(), PluginError> {
        self.store
            .execute(
                "UPDATE plugin_wake_receipts SET message_id = ? WHERE receipt_id = ?",
                vec![
                    SqlParam::Integer(message_id),
                    SqlParam::Text(receipt_id.to_owned()),
                ],
            )
            .await?;
        Ok(())
    }

    /// Joins the outcome of `receipt_id`'s wake.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`].
    pub async fn outcome(
        &self,
        receipt_id: &str,
        outcome: Outcome,
        tool_count: u32,
        at_secs: i64,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "UPDATE plugin_wake_receipts SET outcome = ?, tool_count = ?, outcome_at_secs = ? \
                 WHERE receipt_id = ?",
                vec![
                    SqlParam::Text(outcome.as_str().to_owned()),
                    SqlParam::Integer(i64::from(tool_count)),
                    SqlParam::Integer(at_secs),
                    SqlParam::Text(receipt_id.to_owned()),
                ],
            )
            .await?;
        Ok(())
    }

    /// Receipts made since `since_secs`, newest first, at most `limit`.
    ///
    /// # Errors
    ///
    /// [`PluginError::Storage`] (a corrupt row is skipped, not an error).
    pub async fn since(&self, since_secs: i64, limit: u32) -> Result<Vec<ReceiptRow>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT detail_json, message_id, outcome, tool_count FROM plugin_wake_receipts \
                 WHERE created_at_secs >= ? ORDER BY created_at_secs DESC LIMIT ?",
                vec![
                    SqlParam::Integer(since_secs),
                    SqlParam::Integer(i64::from(limit.min(MAX_RECEIPTS))),
                ],
            )
            .await?;
        Ok(rows.iter().filter_map(row_of).collect())
    }
}

fn row_of(row: &SqlRow) -> Option<ReceiptRow> {
    let detail = row.get("detail_json").and_then(Value::as_str)?;
    let receipt: GateReceipt = match serde_json::from_str(detail) {
        Ok(receipt) => receipt,
        Err(error) => {
            tracing::warn!(%error, "a wake receipt could not be read");
            return None;
        }
    };
    Some(ReceiptRow {
        receipt,
        message_id: row.get("message_id").and_then(Value::as_i64),
        outcome: row
            .get("outcome")
            .and_then(Value::as_str)
            .and_then(Outcome::from_name),
        tool_count: row.get("tool_count").and_then(Value::as_i64),
    })
}
