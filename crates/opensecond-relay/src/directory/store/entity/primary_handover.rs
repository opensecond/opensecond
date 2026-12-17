//! `primary_handovers`: signed primary-role handover records keyed by outgoing primary id.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "SeaORM's model macro writes loaders that await nothing for a table without relations"
)]

use sea_orm::entity::prelude::*;

/// A signed primary-role handover record.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "primary_handovers")]
pub(crate) struct Model {
    /// Outgoing primary's machine id.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) old_machine_id: String,
    /// Promoted primary's machine id.
    pub(crate) new_machine_id: String,
    /// Account user id.
    pub(crate) account: String,
    /// Outgoing primary's Ed25519 public key (32 bytes).
    pub(crate) old_public_key: Vec<u8>,
    /// Promoted primary's Ed25519 public key (32 bytes).
    pub(crate) new_public_key: Vec<u8>,
    /// Outgoing primary's signature over `opensecond key handover v1` (64 bytes).
    pub(crate) old_signature: Vec<u8>,
    /// Promoted primary's counter-signature over `opensecond key handover v1` (64 bytes).
    pub(crate) new_signature: Vec<u8>,
    /// Handover timestamp in milliseconds since Unix epoch.
    pub(crate) handover_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
