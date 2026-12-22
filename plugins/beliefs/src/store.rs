//! Persistence over `PluginStoreHandle` (`plugin_beliefs_*` tables, `plugin:beliefs:*`
//! settings). The tables come from the plugin's migration; every statement here is built with
//! `SeaORM`'s query builder, never written as SQL by hand.

use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use sea_orm::sea_query::{
    Alias, Expr, ExprTrait, OnConflict, Order, Query, SqliteQueryBuilder, Value, Values,
};
use serde_json::Value as Json;

use crate::beliefs::Snapshot;

const STATE: &str = "plugin_beliefs_state";
const RECEIPTS: &str = "plugin_beliefs_receipts";
const KEY_CLOSE_STALE_ASKS: &str = "closeStaleAsks";

/// The longest a receipts page may be.
pub(crate) const MAX_RECEIPTS: u64 = 200;

fn col(name: &'static str) -> Alias {
    Alias::new(name)
}

fn storage(err: impl std::fmt::Display) -> PluginError {
    PluginError::Storage(err.to_string())
}

/// `sea-query` values as the plugin store's positional parameters.
fn params(values: Values) -> Result<Vec<SqlParam>, PluginError> {
    values
        .into_iter()
        .map(|value| match value {
            Value::Bool(v) => Ok(v.map_or(SqlParam::Null, |b| SqlParam::Integer(i64::from(b)))),
            Value::TinyInt(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into()))),
            Value::SmallInt(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into()))),
            Value::Int(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into()))),
            Value::BigInt(v) => Ok(v.map_or(SqlParam::Null, SqlParam::Integer)),
            Value::TinyUnsigned(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into()))),
            Value::SmallUnsigned(v) => {
                Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into())))
            }
            Value::Unsigned(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Integer(n.into()))),
            Value::BigUnsigned(v) => match v {
                None => Ok(SqlParam::Null),
                Some(n) => i64::try_from(n).map(SqlParam::Integer).map_err(storage),
            },
            Value::Float(v) => Ok(v.map_or(SqlParam::Null, |n| SqlParam::Real(n.into()))),
            Value::Double(v) => Ok(v.map_or(SqlParam::Null, SqlParam::Real)),
            Value::String(v) => Ok(v.map_or(SqlParam::Null, SqlParam::Text)),
            Value::Char(v) => Ok(v.map_or(SqlParam::Null, |c| SqlParam::Text(c.to_string()))),
            Value::Bytes(v) => Ok(v.map_or(SqlParam::Null, SqlParam::Blob)),
            other => Err(PluginError::Storage(format!(
                "unsupported statement value {other:?}"
            ))),
        })
        .collect()
}

/// One receipt: what became of an ask.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Receipt {
    pub(crate) event_id: String,
    pub(crate) task_id: i64,
    /// `withdrawn`, `already_closed` or `may_be_stale`.
    pub(crate) outcome: String,
    pub(crate) label: String,
    pub(crate) note: String,
    pub(crate) at_secs: i64,
}

/// The plugin's tables and settings.
#[derive(Clone, Debug)]
pub(crate) struct BeliefsStore {
    handle: PluginStoreHandle,
}

impl BeliefsStore {
    pub(crate) const fn new(handle: PluginStoreHandle) -> Self {
        Self { handle }
    }

    /// The persisted belief state; none on a fresh hut (or one this version can't read).
    pub(crate) async fn load(&self) -> Result<Option<Snapshot>, PluginError> {
        let (sql, values) = Query::select()
            .column(col("state_json"))
            .from(col(STATE))
            .and_where(Expr::col(col("id")).eq(1))
            .build(SqliteQueryBuilder);
        let rows = self.handle.query(&sql, params(values)?).await?;
        let Some(text) = rows
            .first()
            .and_then(|row| row.get("state_json"))
            .and_then(Json::as_str)
        else {
            return Ok(None);
        };
        match serde_json::from_str(text) {
            Ok(snapshot) => Ok(Some(snapshot)),
            Err(err) => {
                tracing::warn!(error = %err, "beliefs: the kept state could not be read; starting afresh");
                Ok(None)
            }
        }
    }

    /// Keeps the whole belief state.
    pub(crate) async fn save(&self, snapshot: &Snapshot, now_secs: i64) -> Result<(), PluginError> {
        let json = serde_json::to_string(snapshot).map_err(storage)?;
        // The one row is replaced whole (`REPLACE INTO`).
        let (sql, values) = Query::insert()
            .replace()
            .into_table(col(STATE))
            .columns([col("id"), col("state_json"), col("updated_at_secs")])
            .values([1.into(), json.into(), now_secs.into()])
            .map_err(storage)?
            .build(SqliteQueryBuilder);
        self.handle.execute(&sql, params(values)?).await?;
        Ok(())
    }

    /// Records a receipt once (by its event id).
    pub(crate) async fn add_receipt(&self, receipt: &Receipt) -> Result<(), PluginError> {
        let (sql, values) = Query::insert()
            .into_table(col(RECEIPTS))
            .columns([
                col("event_id"),
                col("task_id"),
                col("outcome"),
                col("label"),
                col("note"),
                col("at_secs"),
            ])
            .values([
                receipt.event_id.clone().into(),
                receipt.task_id.into(),
                receipt.outcome.clone().into(),
                receipt.label.clone().into(),
                receipt.note.clone().into(),
                receipt.at_secs.into(),
            ])
            .map_err(storage)?
            .on_conflict(OnConflict::column(col("event_id")).do_nothing().to_owned())
            .build(SqliteQueryBuilder);
        self.handle.execute(&sql, params(values)?).await?;
        Ok(())
    }

    /// The latest receipts, newest first.
    pub(crate) async fn receipts(&self, limit: u64) -> Result<Vec<Receipt>, PluginError> {
        let (sql, values) = Query::select()
            .columns([
                col("event_id"),
                col("task_id"),
                col("outcome"),
                col("label"),
                col("note"),
                col("at_secs"),
            ])
            .from(col(RECEIPTS))
            .order_by(col("at_secs"), Order::Desc)
            .order_by(col("event_id"), Order::Asc)
            .limit(limit.clamp(1, MAX_RECEIPTS))
            .build(SqliteQueryBuilder);
        let rows = self.handle.query(&sql, params(values)?).await?;
        Ok(rows.iter().filter_map(receipt_of).collect())
    }

    /// Whether settled asks are taken down (else only receipted). On unless turned off.
    pub(crate) async fn close_stale_asks(&self) -> bool {
        self.handle
            .get_setting(KEY_CLOSE_STALE_ASKS)
            .await
            .ok()
            .flatten()
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub(crate) async fn set_close_stale_asks(&self, on: bool) -> Result<(), PluginError> {
        self.handle
            .set_setting(KEY_CLOSE_STALE_ASKS, Json::Bool(on))
            .await
    }
}

fn receipt_of(row: &SqlRow) -> Option<Receipt> {
    let text = |k: &str| row.get(k).and_then(Json::as_str).map(str::to_owned);
    let int = |k: &str| row.get(k).and_then(Json::as_i64);
    Some(Receipt {
        event_id: text("event_id")?,
        task_id: int("task_id")?,
        outcome: text("outcome")?,
        label: text("label")?,
        note: text("note")?,
        at_secs: int("at_secs")?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_state_row_is_replaced_whole() {
        let (sql, _) = Query::insert()
            .replace()
            .into_table(col(STATE))
            .columns([col("id")])
            .values([1.into()])
            .unwrap()
            .build(SqliteQueryBuilder);
        assert!(sql.starts_with("REPLACE INTO"), "{sql}");
    }

    #[test]
    fn statements_use_positional_parameters_only() {
        let (sql, values) = Query::select()
            .column(col("state_json"))
            .from(col(STATE))
            .and_where(Expr::col(col("id")).eq(1))
            .build(SqliteQueryBuilder);
        assert!(sql.contains(STATE));
        assert!(sql.contains('?'));
        assert_eq!(params(values).unwrap(), vec![SqlParam::Integer(1)]);
    }
}
