//! The prefix ledger (`prefix_ledger`, ADR 0045 Section 5): each live agent session's frozen
//! system prompt bytes and what it has been shown of the changing state.

use jiff::Timestamp;
use sea_orm::sea_query::OnConflict;
use sea_orm::{ActiveValue::Set, DatabaseConnection, EntityTrait};
use sha2::{Digest as _, Sha256};

use crate::DbError;
use crate::entity::prefix_ledger;
use crate::time::{instant, millis};

/// One live session's row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrefixLedgerRow {
    /// The engine's own session id.
    pub session_id: String,
    /// The engine it runs on (`claude`, `acp`).
    pub engine: String,
    /// The Agent it runs as: a key over what the owner chose of its static text.
    pub agent: String,
    /// The key it runs under (a room, for now: `room:<id>`).
    pub lane: String,
    /// The static prefix's epoch it was made under.
    pub prefix_epoch: i64,
    /// The SHA-256 of [`Self::prefix_text`], in lowercase hex ([`prefix_sha256`]); the store
    /// writes it from the text, whatever it is given.
    pub prefix_sha256: String,
    /// The exact system prompt bytes it was started with: what every resume sends.
    pub prefix_text: String,
    /// The hash of the profile it was last shown; none: none shown.
    pub seen_profile: Option<String>,
    /// The hash of the owner's rules it was last shown; none: none shown.
    pub seen_rules: Option<String>,
    /// The channels it was last shown (JSON, the caller's shape).
    pub seen_channels: Option<String>,
    /// The cards it was last shown, by scope (JSON, the caller's shape).
    pub seen_cards: Option<String>,
    /// When the row was made.
    pub created_at: Timestamp,
    /// When it last changed.
    pub updated_at: Timestamp,
}

/// `text`'s SHA-256, in lowercase hex.
#[must_use]
pub fn prefix_sha256(text: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(text.as_bytes());
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from(HEX[usize::from(byte >> 4)]));
        out.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    out
}

/// Reads and writes the prefix ledger.
#[derive(Clone, Debug)]
pub struct PrefixLedgerStore {
    conn: DatabaseConnection,
}

impl PrefixLedgerStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// The row of `session_id`, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::InstantOutOfRange`].
    pub async fn get(&self, session_id: &str) -> Result<Option<PrefixLedgerRow>, DbError> {
        prefix_ledger::Entity::find_by_id(session_id.to_owned())
            .one(&self.conn)
            .await?
            .map(from_row)
            .transpose()
    }

    /// Writes `row` whole (its hash from its text), keeping the time an existing row of its
    /// session was made.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn put(&self, row: &PrefixLedgerRow) -> Result<(), DbError> {
        let model = prefix_ledger::ActiveModel {
            session_id: Set(row.session_id.clone()),
            engine: Set(row.engine.clone()),
            agent: Set(row.agent.clone()),
            lane: Set(row.lane.clone()),
            prefix_epoch: Set(row.prefix_epoch),
            prefix_sha256: Set(prefix_sha256(&row.prefix_text)),
            prefix_text: Set(row.prefix_text.clone()),
            seen_profile: Set(row.seen_profile.clone()),
            seen_rules: Set(row.seen_rules.clone()),
            seen_channels: Set(row.seen_channels.clone()),
            seen_cards: Set(row.seen_cards.clone()),
            created_at: Set(millis(row.created_at)),
            updated_at: Set(millis(row.updated_at)),
        };
        prefix_ledger::Entity::insert(model)
            .on_conflict(
                OnConflict::column(prefix_ledger::Column::SessionId)
                    .update_columns([
                        prefix_ledger::Column::Engine,
                        prefix_ledger::Column::Agent,
                        prefix_ledger::Column::Lane,
                        prefix_ledger::Column::PrefixEpoch,
                        prefix_ledger::Column::PrefixSha256,
                        prefix_ledger::Column::PrefixText,
                        prefix_ledger::Column::SeenProfile,
                        prefix_ledger::Column::SeenRules,
                        prefix_ledger::Column::SeenChannels,
                        prefix_ledger::Column::SeenCards,
                        prefix_ledger::Column::UpdatedAt,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&self.conn)
            .await?;
        Ok(())
    }

    /// Forgets `session_id`'s row; whether it had one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn remove(&self, session_id: &str) -> Result<bool, DbError> {
        let deleted = prefix_ledger::Entity::delete_by_id(session_id.to_owned())
            .exec(&self.conn)
            .await?;
        Ok(deleted.rows_affected > 0)
    }
}

fn from_row(row: prefix_ledger::Model) -> Result<PrefixLedgerRow, DbError> {
    Ok(PrefixLedgerRow {
        session_id: row.session_id,
        engine: row.engine,
        agent: row.agent,
        lane: row.lane,
        prefix_epoch: row.prefix_epoch,
        prefix_sha256: row.prefix_sha256,
        prefix_text: row.prefix_text,
        seen_profile: row.seen_profile,
        seen_rules: row.seen_rules,
        seen_channels: row.seen_channels,
        seen_cards: row.seen_cards,
        created_at: instant(row.created_at)?,
        updated_at: instant(row.updated_at)?,
    })
}
