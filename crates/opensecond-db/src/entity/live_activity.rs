//! `live_activities`: the live activities on each iPhone, and the token that updates each.
#![expect(
    clippy::unused_async_trait_impl,
    reason = "sea-orm's model macro writes async methods with nothing to await for an entity \
              without relations"
)]

use sea_orm::entity::prelude::*;

/// One activity on one iPhone.
#[sea_orm::model]
#[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
#[sea_orm(table_name = "live_activities")]
pub(crate) struct Model {
    /// The iPhone (`devices.id`).
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) device_id: i64,
    /// What it shows: `task-<id>` or `room-<id>`.
    #[sea_orm(primary_key, auto_increment = false)]
    pub(crate) activity_key: String,
    /// The token that updates it; none before the phone sends one, and after the activity is
    /// gone from the phone.
    pub(crate) token: Option<String>,
    /// `sandbox` (a development build) or `production`.
    pub(crate) env: String,
    /// The phone took it off its screen: it is not started there again while its work goes on.
    pub(crate) closed: bool,
    /// When the row last changed.
    pub(crate) updated_at: i64,
}

impl ActiveModelBehavior for ActiveModel {}
