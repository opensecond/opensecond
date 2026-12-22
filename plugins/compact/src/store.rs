//! Scoped persistence over `PluginStoreHandle`: one `plugin_compact_turns` row per finished
//! turn (its token counts and, when scored, its receipt) and the `plugin:compact:config`
//! setting. Plugins reach SQLite only through this namespaced store; the statements here are
//! the plugin's whole data access.

use opensecond_core::RoomId;
use opensecond_core::room_context::TurnUsage;
use opensecond_plugin_sdk::{PluginError, PluginStoreHandle, SqlParam, SqlRow};
use serde_json::Value;

use crate::lab::is_cache_surprise;
use crate::model::{CompactMode, CompactSettings, LedgerTurn, ShadowSample};
use crate::receipt::CompactReceipt;

const KEY_CONFIG: &str = "config";

/// The most turns of one session read back to score its next turn.
pub(crate) const MAX_LEDGER_TURNS: i64 = 400;

/// The most turns read back for stats and receipts.
pub(crate) const MAX_WINDOW_TURNS: i64 = 20_000;

/// Columns every read selects.
const COLUMNS: &str = "id, room_id, session_id, turn_index, message_id, at_secs, mode, model, \
     input_tokens, cache_read_tokens, cache_write_tokens, cache_write_1h_tokens, output_tokens, \
     api_calls, context_tokens, tool_outputs_json, compacted, fresh_session, decision, action, \
     net_saving_usd, tokens_saved_per_turn, receipt_json";

/// One kept turn.
#[derive(Clone, Debug, PartialEq)]
pub struct TurnRecord {
    /// Row id.
    pub id: i64,
    /// The room.
    pub room_id: i64,
    /// The agent session, when known.
    pub session_id: Option<String>,
    /// Its place in the session (1 = the first).
    pub turn_index: u32,
    /// The message that started it.
    pub message_id: Option<i64>,
    /// When it ended (epoch seconds).
    pub at_secs: i64,
    /// The plugin's mode then.
    pub mode: String,
    /// The model, when known.
    pub model: Option<String>,
    /// Full-price input tokens.
    pub input_tokens: u64,
    /// Cache reads.
    pub cache_read_tokens: u64,
    /// Cache writes.
    pub cache_write_tokens: u64,
    /// One-hour cache writes.
    pub cache_write_1h_tokens: u64,
    /// Output tokens.
    pub output_tokens: u64,
    /// Model calls.
    pub api_calls: u32,
    /// Context after the last call.
    pub context_tokens: u64,
    /// Estimated tokens of each tool result.
    pub tool_outputs: Vec<u32>,
    /// The agent compacted its transcript during it.
    pub compacted: bool,
    /// It started a new session.
    pub fresh_session: bool,
    /// `fire` / `hold`, when scored.
    pub decision: Option<String>,
    /// The action bunyan named, when scored.
    pub action: Option<String>,
    /// The named action's predicted saving, when scored.
    pub net_saving_usd: Option<f64>,
    /// Context tokens the named action would not resend each turn, when scored.
    pub tokens_saved_per_turn: Option<u64>,
    /// The receipt, when scored.
    pub receipt: Option<CompactReceipt>,
}

impl TurnRecord {
    /// Every input token sent.
    #[must_use]
    pub const fn prompt_tokens(&self) -> u64 {
        self.input_tokens
            .saturating_add(self.cache_read_tokens)
            .saturating_add(self.cache_write_tokens)
    }

    /// As a ledger entry for scoring the session's next turn.
    #[must_use]
    pub fn ledger(&self) -> LedgerTurn {
        LedgerTurn {
            turn_index: self.turn_index,
            at_secs: self.at_secs,
            context_tokens: self.context_tokens,
            tool_outputs: self.tool_outputs.clone(),
            compacted: self.compacted,
            one_hour_cache: self.cache_write_1h_tokens.saturating_mul(2) > self.cache_write_tokens,
        }
    }

    /// As a shadow-gate sample.
    #[must_use]
    pub fn shadow_sample(&self) -> ShadowSample {
        ShadowSample {
            at_secs: self.at_secs,
            scored: self.decision.is_some(),
            cache_surprise: self.receipt.as_ref().is_some_and(is_cache_surprise),
        }
    }
}

/// What a new row holds besides the turn's usage.
#[derive(Clone, Debug)]
pub(crate) struct NewTurn<'a> {
    pub(crate) usage: &'a TurnUsage,
    pub(crate) turn_index: u32,
    pub(crate) message_id: Option<i64>,
    pub(crate) mode: CompactMode,
    pub(crate) scored: Option<Scored<'a>>,
}

/// A turn's scoring, kept with it.
#[derive(Clone, Debug)]
pub(crate) struct Scored<'a> {
    pub(crate) decision: &'a str,
    pub(crate) action: &'a str,
    pub(crate) net_saving_usd: f64,
    pub(crate) tokens_saved_per_turn: u64,
    pub(crate) receipt: &'a CompactReceipt,
}

/// The plugin's store.
#[derive(Clone, Debug)]
pub(crate) struct CompactStore {
    store: PluginStoreHandle,
}

impl CompactStore {
    pub(crate) const fn new(store: PluginStoreHandle) -> Self {
        Self { store }
    }

    pub(crate) async fn settings(&self) -> Result<CompactSettings, PluginError> {
        Ok(self
            .store
            .get_setting_as::<CompactSettings>(KEY_CONFIG)
            .await?
            .unwrap_or_default())
    }

    pub(crate) async fn save_settings(
        &self,
        settings: &CompactSettings,
    ) -> Result<(), PluginError> {
        self.store.set_setting_as(KEY_CONFIG, settings).await
    }

    pub(crate) async fn insert(&self, turn: &NewTurn<'_>) -> Result<(), PluginError> {
        let u = turn.usage;
        let tools = serde_json::to_string(&u.tool_outputs)
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let receipt = turn
            .scored
            .as_ref()
            .map(|s| serde_json::to_string(s.receipt))
            .transpose()
            .map_err(|err| PluginError::Storage(err.to_string()))?;
        let scored = turn.scored.as_ref();
        self.store
            .execute(
                "INSERT INTO plugin_compact_turns \
                 (room_id, session_id, turn_index, message_id, at_secs, mode, model, \
                  input_tokens, cache_read_tokens, cache_write_tokens, cache_write_1h_tokens, \
                  output_tokens, api_calls, context_tokens, tool_outputs_json, compacted, \
                  fresh_session, decision, action, net_saving_usd, tokens_saved_per_turn, \
                  receipt_json) \
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlParam::Integer(u.room.get()),
                    u.session_id.clone().into(),
                    SqlParam::Integer(i64::from(turn.turn_index)),
                    turn.message_id.into(),
                    SqlParam::Integer(u.at.as_second()),
                    turn.mode.as_str().into(),
                    u.model.clone().into(),
                    int(u.input_tokens),
                    int(u.cache_read_tokens),
                    int(u.cache_write_tokens),
                    int(u.cache_write_1h_tokens),
                    int(u.output_tokens),
                    SqlParam::Integer(i64::from(u.api_calls)),
                    int(u.context_tokens),
                    SqlParam::Text(tools),
                    u.compacted.into(),
                    u.fresh_session.into(),
                    scored.map(|s| s.decision).into(),
                    scored.map(|s| s.action).into(),
                    scored.map(|s| s.net_saving_usd).into(),
                    scored.map_or(SqlParam::Null, |s| int(s.tokens_saved_per_turn)),
                    receipt.into(),
                ],
            )
            .await?;
        Ok(())
    }

    /// The room's latest session's turns, oldest first (at most [`MAX_LEDGER_TURNS`]).
    pub(crate) async fn latest_session(
        &self,
        room: RoomId,
    ) -> Result<Vec<TurnRecord>, PluginError> {
        let rows = self
            .store
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM plugin_compact_turns WHERE room_id = ? \
                     ORDER BY id DESC LIMIT ?"
                ),
                vec![
                    SqlParam::Integer(room.get()),
                    SqlParam::Integer(MAX_LEDGER_TURNS),
                ],
            )
            .await?;
        let records = rows.iter().map(record).collect::<Result<Vec<_>, _>>()?;
        let Some(first) = records.first() else {
            return Ok(Vec::new());
        };
        let session = first.session_id.clone();
        let mut same: Vec<TurnRecord> = records
            .into_iter()
            .take_while(|r| r.session_id == session)
            .collect();
        // A fresh start begins the session: drop anything before it.
        if let Some(start) = same.iter().position(|r| r.fresh_session) {
            same.truncate(start + 1);
        }
        same.reverse();
        Ok(same)
    }

    /// The room's last kept turn.
    pub(crate) async fn last_turn(&self, room: RoomId) -> Result<Option<TurnRecord>, PluginError> {
        let rows = self
            .store
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM plugin_compact_turns WHERE room_id = ? \
                     ORDER BY id DESC LIMIT 1"
                ),
                vec![SqlParam::Integer(room.get())],
            )
            .await?;
        rows.first().map(record).transpose()
    }

    /// The room's earlier sessions' lengths in turns, since `since_secs`, without `current`.
    pub(crate) async fn session_lengths(
        &self,
        room: RoomId,
        since_secs: i64,
        current: Option<&str>,
    ) -> Result<Vec<u32>, PluginError> {
        let rows = self
            .store
            .query(
                "SELECT session_id, MAX(turn_index) AS turns FROM plugin_compact_turns \
                 WHERE room_id = ? AND at_secs >= ? AND session_id IS NOT NULL \
                 GROUP BY session_id",
                vec![SqlParam::Integer(room.get()), SqlParam::Integer(since_secs)],
            )
            .await?;
        Ok(rows
            .iter()
            .filter(|row| opt_str(row, "session_id").as_deref() != current)
            .filter_map(|row| u32::try_from(int_of(row, "turns")).ok())
            .collect())
    }

    /// The base prompt of a fresh session: the smallest first-turn context seen, less that
    /// turn's own tool results, in this room (else in any).
    pub(crate) async fn base_tokens(&self, room: RoomId) -> Result<Option<u64>, PluginError> {
        for scoped in [true, false] {
            let (filter, params) = if scoped {
                ("AND room_id = ?", vec![SqlParam::Integer(room.get())])
            } else {
                ("", Vec::new())
            };
            let rows = self
                .store
                .query(
                    &format!(
                        "SELECT {COLUMNS} FROM plugin_compact_turns \
                         WHERE fresh_session = 1 AND turn_index = 1 {filter} \
                         ORDER BY id DESC LIMIT 20"
                    ),
                    params,
                )
                .await?;
            let base = rows
                .iter()
                .map(record)
                .collect::<Result<Vec<_>, _>>()?
                .iter()
                .filter(|r| r.context_tokens > 0)
                .map(|r| {
                    let tools: u64 = r.tool_outputs.iter().map(|&t| u64::from(t)).sum();
                    r.context_tokens.saturating_sub(tools)
                })
                .min();
            if base.is_some() {
                return Ok(base);
            }
        }
        Ok(None)
    }

    /// Every turn since `since_secs`, oldest first (at most [`MAX_WINDOW_TURNS`], the newest).
    pub(crate) async fn since(&self, since_secs: i64) -> Result<Vec<TurnRecord>, PluginError> {
        let rows = self
            .store
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM plugin_compact_turns WHERE at_secs >= ? \
                     ORDER BY id DESC LIMIT ?"
                ),
                vec![
                    SqlParam::Integer(since_secs),
                    SqlParam::Integer(MAX_WINDOW_TURNS),
                ],
            )
            .await?;
        let mut records = rows.iter().map(record).collect::<Result<Vec<_>, _>>()?;
        records.reverse();
        Ok(records)
    }

    /// Every shadow turn kept (within the 90-day retention window), oldest first.
    pub(crate) async fn shadow_turns(&self) -> Result<Vec<TurnRecord>, PluginError> {
        let rows = self
            .store
            .query(
                &format!(
                    "SELECT {COLUMNS} FROM plugin_compact_turns WHERE mode = 'shadow' \
                     ORDER BY id DESC LIMIT ?"
                ),
                vec![SqlParam::Integer(MAX_WINDOW_TURNS)],
            )
            .await?;
        let mut records = rows.iter().map(record).collect::<Result<Vec<_>, _>>()?;
        records.reverse();
        Ok(records)
    }

    /// Removes turns that ended before `cutoff_secs`.
    pub(crate) async fn prune_before(&self, cutoff_secs: i64) -> Result<u64, PluginError> {
        self.store
            .execute(
                "DELETE FROM plugin_compact_turns WHERE at_secs < ?",
                vec![SqlParam::Integer(cutoff_secs)],
            )
            .await
    }
}

fn int(value: u64) -> SqlParam {
    SqlParam::Integer(i64::try_from(value).unwrap_or(i64::MAX))
}

fn int_of(row: &SqlRow, key: &str) -> i64 {
    row.get(key).and_then(Value::as_i64).unwrap_or(0)
}

fn uint_of(row: &SqlRow, key: &str) -> u64 {
    u64::try_from(int_of(row, key)).unwrap_or(0)
}

fn opt_str(row: &SqlRow, key: &str) -> Option<String> {
    row.get(key).and_then(Value::as_str).map(str::to_owned)
}

fn record(row: &SqlRow) -> Result<TurnRecord, PluginError> {
    let tool_outputs = opt_str(row, "tool_outputs_json")
        .map(|raw| serde_json::from_str::<Vec<u32>>(&raw))
        .transpose()
        .map_err(|err| PluginError::Storage(format!("corrupt compact tool outputs: {err}")))?
        .unwrap_or_default();
    // A receipt this version can't read is shown as unscored rather than failing the read.
    let receipt = opt_str(row, "receipt_json")
        .and_then(|raw| serde_json::from_str::<CompactReceipt>(&raw).ok());
    Ok(TurnRecord {
        id: int_of(row, "id"),
        room_id: int_of(row, "room_id"),
        session_id: opt_str(row, "session_id"),
        turn_index: u32::try_from(int_of(row, "turn_index")).unwrap_or(0),
        message_id: row.get("message_id").and_then(Value::as_i64),
        at_secs: int_of(row, "at_secs"),
        mode: opt_str(row, "mode").unwrap_or_default(),
        model: opt_str(row, "model"),
        input_tokens: uint_of(row, "input_tokens"),
        cache_read_tokens: uint_of(row, "cache_read_tokens"),
        cache_write_tokens: uint_of(row, "cache_write_tokens"),
        cache_write_1h_tokens: uint_of(row, "cache_write_1h_tokens"),
        output_tokens: uint_of(row, "output_tokens"),
        api_calls: u32::try_from(int_of(row, "api_calls")).unwrap_or(0),
        context_tokens: uint_of(row, "context_tokens"),
        tool_outputs,
        compacted: int_of(row, "compacted") != 0,
        fresh_session: int_of(row, "fresh_session") != 0,
        decision: opt_str(row, "decision"),
        action: opt_str(row, "action"),
        net_saving_usd: row.get("net_saving_usd").and_then(Value::as_f64),
        tokens_saved_per_turn: row
            .get("tokens_saved_per_turn")
            .and_then(Value::as_i64)
            .and_then(|v| u64::try_from(v).ok()),
        receipt,
    })
}
