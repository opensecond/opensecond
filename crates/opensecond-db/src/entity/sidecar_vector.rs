//! `vecs` schema inside the sidecar `vecs.db` database, carrying `(space_id, room_id)` scope
//! columns for mandatory pre-top-k vector filtering. Legacy `main.vecs` continues to use
//! [`super::doc_vector`].
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// A scoped embedding vector stored in sidecar `vecs.db`.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "vecs")]
pub(crate) struct Model {
    /// The piece's id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: i64,
    /// Quantized or encoded vector bytes.
    pub(crate) v: Vec<u8>,
    /// Owning Space id (`None` only for globally shared facts or unscoped legacy vectors).
    pub(crate) space_id: Option<i64>,
    /// Owning Room id (set for chat messages and room-bound tasks; `None` otherwise).
    pub(crate) room_id: Option<i64>,
}

impl ActiveModelBehavior for ActiveModel {}
