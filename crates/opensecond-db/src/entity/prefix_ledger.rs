//! `prefix_ledger`: the frozen system prompt bytes of each live agent session, and what it has
//! been shown of the changing state (ADR 0045 Section 5).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One live session's prefix and what it has seen.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "prefix_ledger")]
pub(crate) struct Model {
    /// The engine's own session id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) session_id: String,
    /// The engine it runs on (`claude`, `acp`).
    pub(crate) engine: String,
    /// The Agent it runs as: what the owner chose of its static text.
    pub(crate) agent: String,
    /// The key it runs under (a room, for now).
    pub(crate) lane: String,
    /// The static prefix's epoch it was made under.
    pub(crate) prefix_epoch: i64,
    /// The SHA-256 of `prefix_text`, in hex.
    pub(crate) prefix_sha256: String,
    /// The exact system prompt bytes it was started with.
    pub(crate) prefix_text: String,
    /// The hash of the profile it was last shown.
    pub(crate) seen_profile: Option<String>,
    /// The hash of the owner's rules it was last shown.
    pub(crate) seen_rules: Option<String>,
    /// The channels it was last shown (JSON).
    pub(crate) seen_channels: Option<String>,
    /// The cards it was last shown, by scope (JSON).
    pub(crate) seen_cards: Option<String>,
    /// When the row was made (epoch millis).
    pub(crate) created_at: i64,
    /// When it last changed (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
