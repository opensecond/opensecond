//! `room_compute_overrides`: per-room compute overrides (`device`, `instance_id`, `driver`,
//! `model`, `options_json`, `mode`) keyed by `room_id`.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]
#![expect(
    clippy::struct_field_names,
    reason = "SeaORM requires the entity struct to be named Model, and the table has a model column"
)]

use sea_orm::entity::prelude::*;

/// One room's persisted compute override row.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "room_compute_overrides")]
pub(crate) struct Model {
    /// Target room id (`rooms.id`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) room_id: i64,
    /// Machine or runner device name.
    pub(crate) device: String,
    /// Provider account or instance identifier on `device`.
    pub(crate) instance_id: String,
    /// Compute driver slug (`claude`, `acp`, `codex`, `opencode`, `http`).
    pub(crate) driver: String,
    /// Model identifier passed to the driver.
    pub(crate) model: String,
    /// Serialized driver options JSON map.
    pub(crate) options_json: String,
    /// Optional `RuntimeMode` word (`supervised`, `auto-edits`, `auto`, `full`).
    pub(crate) mode: Option<String>,
    /// Last update timestamp (epoch millis).
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
