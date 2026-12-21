//! `live_activity_start_tokens`: each iPhone's token that starts live activities on it.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "sea-orm's model macro writes async methods with nothing to await for an entity \
              without relations"
)]

use sea_orm::entity::prelude::*;

/// One iPhone's start token.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "live_activity_start_tokens")]
pub(crate) struct Model {
    /// The signed-in device that registered it (`devices.id`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) device_id: i64,
    /// The token, in hex digits.
    pub(crate) token: String,
    /// `sandbox` (a development build) or `production`.
    pub(crate) env: String,
    /// When the phone last registered it.
    pub(crate) registered_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
