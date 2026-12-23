//! `vecs`: a piece's embedding vector (quantized `i8` + `f32` scale, `f16`, or legacy
//! little-endian `f32`s), stored in the sibling `vecs.db` sidecar database (and kept as an empty
//! legacy table in `opensecond.db` for schema and trigger compatibility).
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// A vector.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "vecs")]
pub(crate) struct Model {
    /// The piece's id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) id: i64,
    /// The vector.
    pub(crate) v: Vec<u8>,
}

impl ActiveModelBehavior for ActiveModel {}
