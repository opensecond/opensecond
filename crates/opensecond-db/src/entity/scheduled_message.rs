//! `scheduled_messages`: user messages scheduled for future delivery.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// One scheduled message row.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "scheduled_messages")]
pub(crate) struct Model {
    /// The scheduled message's primary key.
    #[sea_orm(primary_key)]
    pub(crate) id: i64,
    /// Target room id (`rooms.id`, `ON DELETE CASCADE`).
    pub(crate) room_id: i64,
    /// Message text to deliver.
    pub(crate) text: String,
    /// Serialized JSON array of attached files.
    pub(crate) files_json: String,
    /// Optional target message id this scheduled message replies to.
    pub(crate) reply_to: Option<i64>,
    /// Optional excerpt quoted from `reply_to`.
    pub(crate) reply_quote: Option<String>,
    /// Serialized JSON array of structured quotes.
    pub(crate) quotes_json: String,
    /// Scheduled delivery instant (epoch millis).
    pub(crate) deliver_at: i64,
    /// Lifecycle status (`"pending"`, `"delivering"`, `"delivered"`, `"cancelled"`).
    pub(crate) status: String,
    /// Creation timestamp (epoch millis).
    pub(crate) created_at: i64,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
