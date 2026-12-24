//! Plugin-isolated SQLite persistence backed by `plugin_ops_config` and `plugin_ops_reports`.

use opensecond_api::ids::{MessageId, RoomId};
use opensecond_api::ops::{IncidentReportBlock, OpsReportReceiptBlock, OpsReportStatus};
use opensecond_api::time::Timestamp;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

const CONFIG_TARGET_ROOM_KEY: &str = "target_room_id";

/// Parameters required to atomically reserve a new report id before posting.
pub(crate) struct ReserveReportParams<'a> {
    pub(crate) source_room_id: RoomId,
    pub(crate) source_message_id: MessageId,
    pub(crate) target_room_id: RoomId,
    pub(crate) target_room_name: &'a str,
    pub(crate) client_report_id: Option<&'a str>,
    pub(crate) client_reported_at_ms: Option<i64>,
    pub(crate) previous_report_id: Option<i64>,
    pub(crate) note: Option<&'a str>,
    pub(crate) created_at_ms: i64,
}

/// Fields persisted when transitioning a report's lifecycle status.
pub(crate) struct StatusUpdateParams<'a> {
    pub(crate) report_id: i64,
    pub(crate) status: &'a OpsReportStatus,
    pub(crate) picked_up_by: Option<&'a str>,
    pub(crate) picked_up_at_ms: Option<i64>,
    pub(crate) resolved_at_ms: Option<i64>,
    pub(crate) resolution: Option<&'a str>,
    pub(crate) incident: &'a IncidentReportBlock,
    pub(crate) receipt: &'a OpsReportReceiptBlock,
}

/// Stored report record loaded from `plugin_ops_reports`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredOpsReport {
    pub(crate) id: i64,
    pub(crate) source_room_id: RoomId,
    pub(crate) source_message_id: MessageId,
    pub(crate) target_room_id: RoomId,
    pub(crate) target_room_name: String,
    pub(crate) report_message_id: MessageId,
    pub(crate) status: OpsReportStatus,
    pub(crate) client_reported_at_ms: Option<i64>,
    pub(crate) previous_report_id: Option<i64>,
    pub(crate) picked_up_by: Option<String>,
    pub(crate) picked_up_at_ms: Option<i64>,
    pub(crate) resolved_at_ms: Option<i64>,
    pub(crate) resolution: Option<String>,
    pub(crate) note: Option<String>,
    pub(crate) incident_json: String,
    pub(crate) receipt_json: String,
    pub(crate) created_at_ms: i64,
}

impl StoredOpsReport {
    pub(crate) fn decode_incident(&self) -> Result<IncidentReportBlock, PluginError> {
        serde_json::from_str(&self.incident_json)
            .map_err(|err| PluginError::Storage(format!("decode incident_json: {err}")))
    }

    pub(crate) fn decode_receipt(&self) -> Result<OpsReportReceiptBlock, PluginError> {
        serde_json::from_str(&self.receipt_json)
            .map_err(|err| PluginError::Storage(format!("decode receipt_json: {err}")))
    }

    pub(crate) fn reported_at(&self) -> Timestamp {
        ms_to_api(self.created_at_ms)
    }

    pub(crate) fn client_reported_at(&self) -> Option<Timestamp> {
        self.client_reported_at_ms.map(ms_to_api)
    }

    pub(crate) fn picked_up_at(&self) -> Option<Timestamp> {
        self.picked_up_at_ms.map(ms_to_api)
    }

    pub(crate) fn resolved_at(&self) -> Option<Timestamp> {
        self.resolved_at_ms.map(ms_to_api)
    }
}

fn ms_to_api(ms: i64) -> Timestamp {
    jiff::Timestamp::from_millisecond(ms).map_or_else(
        |_| Timestamp::new("1970-01-01T00:00:00.000Z"),
        opensecond_plugin_sdk::timestamp_to_api,
    )
}

const REPORT_SELECT_COLS: &str = "id, source_room_id, source_message_id, target_room_id, \
    target_room_name, report_message_id, status, client_reported_at, previous_report_id, \
    picked_up_by, picked_up_at, resolved_at, resolution, note, incident_json, receipt_json, \
    created_at";

/// Typed storage wrapper over [`PluginStoreHandle`] for the Ops plugin.
#[derive(Clone, Debug)]
pub(crate) struct OpsPluginStore {
    store: PluginStoreHandle,
}

impl OpsPluginStore {
    pub(crate) fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn get_target_room_id(&self) -> Result<Option<RoomId>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT value FROM plugin_ops_config WHERE key = ?",
                vec![SqlParam::Text(CONFIG_TARGET_ROOM_KEY.to_owned())],
            )
            .await?;
        let raw = rows
            .first()
            .and_then(|row| row.get("value"))
            .and_then(Value::as_str);
        Ok(raw
            .and_then(|v| v.trim().parse::<i64>().ok())
            .filter(|id| *id > 0)
            .map(RoomId::new))
    }

    pub(crate) async fn set_target_room_id(
        &self,
        room_id: Option<RoomId>,
        now_ms: i64,
    ) -> Result<(), PluginError> {
        match room_id {
            Some(id) => {
                self.store
                    .execute(
                        "INSERT OR REPLACE INTO plugin_ops_config (key, value, updated_at) \
                         VALUES (?, ?, ?)",
                        vec![
                            SqlParam::Text(CONFIG_TARGET_ROOM_KEY.to_owned()),
                            SqlParam::Text(id.get().to_string()),
                            SqlParam::Integer(now_ms),
                        ],
                    )
                    .await?;
            }
            None => {
                self.store
                    .execute(
                        "DELETE FROM plugin_ops_config WHERE key = ?",
                        vec![SqlParam::Text(CONFIG_TARGET_ROOM_KEY.to_owned())],
                    )
                    .await?;
            }
        }
        Ok(())
    }

    pub(crate) async fn find_by_id(
        &self,
        report_id: i64,
    ) -> Result<Option<StoredOpsReport>, PluginError> {
        let sql =
            format!("SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports WHERE id = ? LIMIT 1");
        let rows = self
            .store
            .query(&sql, vec![SqlParam::Integer(report_id)])
            .await?;
        rows.first().map(decode_row).transpose()
    }

    pub(crate) async fn find_by_client_report_id(
        &self,
        client_report_id: &str,
    ) -> Result<Option<StoredOpsReport>, PluginError> {
        let sql = format!(
            "SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports \
             WHERE client_report_id = ? LIMIT 1"
        );
        let rows = self
            .store
            .query(&sql, vec![SqlParam::Text(client_report_id.to_owned())])
            .await?;
        rows.first().map(decode_row).transpose()
    }

    pub(crate) async fn find_active_by_source_and_target(
        &self,
        source_message_id: MessageId,
        target_room_id: RoomId,
    ) -> Result<Option<StoredOpsReport>, PluginError> {
        let sql = format!(
            "SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports \
             WHERE source_message_id = ? AND target_room_id = ? AND status != 'resolved' \
             ORDER BY id DESC LIMIT 1"
        );
        let rows = self
            .store
            .query(
                &sql,
                vec![
                    SqlParam::Integer(source_message_id.get()),
                    SqlParam::Integer(target_room_id.get()),
                ],
            )
            .await?;
        rows.first().map(decode_row).transpose()
    }

    pub(crate) async fn find_latest_by_source_and_target(
        &self,
        source_message_id: MessageId,
        target_room_id: RoomId,
    ) -> Result<Option<StoredOpsReport>, PluginError> {
        let sql = format!(
            "SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports \
             WHERE source_message_id = ? AND target_room_id = ? AND report_message_id > 0 \
             ORDER BY id DESC LIMIT 1"
        );
        let rows = self
            .store
            .query(
                &sql,
                vec![
                    SqlParam::Integer(source_message_id.get()),
                    SqlParam::Integer(target_room_id.get()),
                ],
            )
            .await?;
        rows.first().map(decode_row).transpose()
    }

    /// Reserves a monotonic report id for a new active report.
    ///
    /// Enforces both the partial unique index on active `(source_message_id, target_room_id)` and
    /// the unique index on non-null `client_report_id`. Returns `Ok(None)` when another active
    /// report or matching `client_report_id` won the race.
    pub(crate) async fn reserve_report(
        &self,
        params: ReserveReportParams<'_>,
    ) -> Result<Option<i64>, PluginError> {
        let affected = self
            .store
            .execute(
                "INSERT OR IGNORE INTO plugin_ops_reports \
                 (source_room_id, source_message_id, target_room_id, target_room_name, \
                  report_message_id, status, client_report_id, client_reported_at, \
                  previous_report_id, note, incident_json, receipt_json, created_at) \
                 VALUES (?, ?, ?, ?, 0, ?, ?, ?, ?, ?, '{}', '{}', ?)",
                vec![
                    SqlParam::Integer(params.source_room_id.get()),
                    SqlParam::Integer(params.source_message_id.get()),
                    SqlParam::Integer(params.target_room_id.get()),
                    SqlParam::Text(params.target_room_name.to_owned()),
                    SqlParam::Text(OpsReportStatus::Open.as_str().to_owned()),
                    SqlParam::from(params.client_report_id.map(ToOwned::to_owned)),
                    SqlParam::from(params.client_reported_at_ms),
                    SqlParam::from(params.previous_report_id),
                    SqlParam::from(params.note.map(ToOwned::to_owned)),
                    SqlParam::Integer(params.created_at_ms),
                ],
            )
            .await?;
        if affected == 0 {
            return Ok(None);
        }
        let rows = self
            .store
            .query(
                "SELECT id FROM plugin_ops_reports \
                 WHERE source_message_id = ? AND target_room_id = ? AND status != 'resolved' \
                 ORDER BY id DESC LIMIT 1",
                vec![
                    SqlParam::Integer(params.source_message_id.get()),
                    SqlParam::Integer(params.target_room_id.get()),
                ],
            )
            .await?;
        let id = rows
            .first()
            .and_then(|row| row.get("id"))
            .and_then(Value::as_i64)
            .ok_or_else(|| PluginError::Storage("reserved ops report id missing".to_owned()))?;
        Ok(Some(id))
    }

    pub(crate) async fn finalize_report(
        &self,
        report_id: i64,
        report_message_id: MessageId,
        incident: &IncidentReportBlock,
        receipt: &OpsReportReceiptBlock,
    ) -> Result<(), PluginError> {
        let incident_json = serde_json::to_string(incident)
            .map_err(|err| PluginError::Storage(format!("encode incident_json: {err}")))?;
        let receipt_json = serde_json::to_string(receipt)
            .map_err(|err| PluginError::Storage(format!("encode receipt_json: {err}")))?;
        self.store
            .execute(
                "UPDATE plugin_ops_reports \
                 SET report_message_id = ?, incident_json = ?, receipt_json = ? \
                 WHERE id = ?",
                vec![
                    SqlParam::Integer(report_message_id.get()),
                    SqlParam::Text(incident_json),
                    SqlParam::Text(receipt_json),
                    SqlParam::Integer(report_id),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn update_status(
        &self,
        params: StatusUpdateParams<'_>,
    ) -> Result<(), PluginError> {
        let incident_json = serde_json::to_string(params.incident)
            .map_err(|err| PluginError::Storage(format!("encode incident_json: {err}")))?;
        let receipt_json = serde_json::to_string(params.receipt)
            .map_err(|err| PluginError::Storage(format!("encode receipt_json: {err}")))?;
        self.store
            .execute(
                "UPDATE plugin_ops_reports \
                 SET status = ?, picked_up_by = ?, picked_up_at = ?, resolved_at = ?, \
                     resolution = ?, incident_json = ?, receipt_json = ? \
                 WHERE id = ?",
                vec![
                    SqlParam::Text(params.status.as_str().to_owned()),
                    SqlParam::from(params.picked_up_by.map(ToOwned::to_owned)),
                    SqlParam::from(params.picked_up_at_ms),
                    SqlParam::from(params.resolved_at_ms),
                    SqlParam::from(params.resolution.map(ToOwned::to_owned)),
                    SqlParam::Text(incident_json),
                    SqlParam::Text(receipt_json),
                    SqlParam::Integer(params.report_id),
                ],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn release_pending_reservation(
        &self,
        report_id: i64,
    ) -> Result<(), PluginError> {
        self.store
            .execute(
                "DELETE FROM plugin_ops_reports WHERE id = ? AND report_message_id = 0",
                vec![SqlParam::Integer(report_id)],
            )
            .await?;
        Ok(())
    }

    pub(crate) async fn list_reports(
        &self,
        message_id: Option<MessageId>,
        limit: i64,
    ) -> Result<Vec<StoredOpsReport>, PluginError> {
        let rows = if let Some(mid) = message_id {
            let sql = format!(
                "SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports \
                 WHERE report_message_id > 0 AND source_message_id = ? \
                 ORDER BY created_at DESC, id DESC LIMIT ?"
            );
            self.store
                .query(
                    &sql,
                    vec![SqlParam::Integer(mid.get()), SqlParam::Integer(limit)],
                )
                .await?
        } else {
            let sql = format!(
                "SELECT {REPORT_SELECT_COLS} FROM plugin_ops_reports \
                 WHERE report_message_id > 0 \
                 ORDER BY created_at DESC, id DESC LIMIT ?"
            );
            self.store
                .query(&sql, vec![SqlParam::Integer(limit)])
                .await?
        };
        rows.iter().map(decode_row).collect()
    }
}

fn col_i64(row: &SqlRow, key: &str) -> Result<i64, PluginError> {
    row.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| PluginError::Storage(format!("missing integer column '{key}'")))
}

fn col_string(row: &SqlRow, key: &str) -> Result<String, PluginError> {
    row.get(key)
        .and_then(Value::as_str)
        .map(ToOwned::to_owned)
        .ok_or_else(|| PluginError::Storage(format!("missing text column '{key}'")))
}

fn decode_row(row: &SqlRow) -> Result<StoredOpsReport, PluginError> {
    Ok(StoredOpsReport {
        id: col_i64(row, "id")?,
        source_room_id: RoomId::new(col_i64(row, "source_room_id")?),
        source_message_id: MessageId::new(col_i64(row, "source_message_id")?),
        target_room_id: RoomId::new(col_i64(row, "target_room_id")?),
        target_room_name: col_string(row, "target_room_name")?,
        report_message_id: MessageId::new(col_i64(row, "report_message_id")?),
        status: OpsReportStatus::from(col_string(row, "status")?),
        client_reported_at_ms: row.get("client_reported_at").and_then(Value::as_i64),
        previous_report_id: row.get("previous_report_id").and_then(Value::as_i64),
        picked_up_by: row
            .get("picked_up_by")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        picked_up_at_ms: row.get("picked_up_at").and_then(Value::as_i64),
        resolved_at_ms: row.get("resolved_at").and_then(Value::as_i64),
        resolution: row
            .get("resolution")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        note: row
            .get("note")
            .and_then(Value::as_str)
            .map(ToOwned::to_owned),
        incident_json: col_string(row, "incident_json")?,
        receipt_json: col_string(row, "receipt_json")?,
        created_at_ms: col_i64(row, "created_at")?,
    })
}
