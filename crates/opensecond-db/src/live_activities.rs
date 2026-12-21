//! iPhones' live activities: the token that starts them on each phone, and each activity with
//! the token that updates it. A device's rows go when it is signed out
//! ([`SessionStore::sign_out`](crate::SessionStore::sign_out)).
//!
//! An activity's row is kept from its start to the end of its work, also without a token: the
//! phone hasn't sent it yet, or it took the activity off its screen. Either way the server does
//! not start it there again.

use jiff::Timestamp;
use opensecond_core::DeviceId;
use opensecond_core::live_activity::{ActivityKey, LiveActivityToken};
use opensecond_core::push::{ApnsDevice, ApnsEnv};
use sea_orm::sea_query::{Expr, OnConflict};
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, PaginatorTrait, QueryFilter,
    QueryOrder, QuerySelect,
};

use crate::DbError;
use crate::entity::{live_activity, live_activity_start_token};
use crate::time::millis;

/// An iPhone that takes live activity pushes: the device, and where to push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiveActivityDevice {
    /// The signed-in device.
    pub device: DeviceId,
    /// Its token and Apple's service for it.
    pub address: ApnsDevice,
}

/// Reads and writes the phones' live activities.
#[derive(Clone, Debug)]
pub struct LiveActivityStore {
    conn: DatabaseConnection,
}

impl LiveActivityStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Keeps the token that starts activities on `device`, in place of the one before.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when `device` is not a device's id.
    pub async fn register_start(
        &self,
        device: DeviceId,
        token: &LiveActivityToken,
        env: ApnsEnv,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let row = live_activity_start_token::ActiveModel {
            device_id: Set(device.get()),
            token: Set(token.as_str().to_owned()),
            env: Set(env.as_str().to_owned()),
            registered_at: Set(millis(now)),
        };
        live_activity_start_token::Entity::insert(row)
            .on_conflict(
                OnConflict::column(live_activity_start_token::Column::DeviceId)
                    .update_columns([
                        live_activity_start_token::Column::Token,
                        live_activity_start_token::Column::Env,
                        live_activity_start_token::Column::RegisteredAt,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&self.conn)
            .await?;
        Ok(())
    }

    /// Keeps the token that updates `key` on `device`, in place of the one before.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when `device` is not a device's id.
    pub async fn register(
        &self,
        device: DeviceId,
        key: ActivityKey,
        token: &LiveActivityToken,
        env: ApnsEnv,
        now: Timestamp,
    ) -> Result<(), DbError> {
        self.put(device, key, Some(token.as_str().to_owned()), env, now)
            .await
    }

    /// Notes that the server started `key` on `device`, whose token for it is still to come.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], also when `device` is not a device's id.
    pub async fn started(
        &self,
        device: DeviceId,
        key: ActivityKey,
        env: ApnsEnv,
        now: Timestamp,
    ) -> Result<(), DbError> {
        self.put(device, key, None, env, now).await
    }

    async fn put(
        &self,
        device: DeviceId,
        key: ActivityKey,
        token: Option<String>,
        env: ApnsEnv,
        now: Timestamp,
    ) -> Result<(), DbError> {
        let row = live_activity::ActiveModel {
            device_id: Set(device.get()),
            activity_key: Set(key.to_string()),
            token: Set(token),
            env: Set(env.as_str().to_owned()),
            closed: Set(false),
            updated_at: Set(millis(now)),
        };
        live_activity::Entity::insert(row)
            .on_conflict(
                OnConflict::columns([
                    live_activity::Column::DeviceId,
                    live_activity::Column::ActivityKey,
                ])
                .update_columns([
                    live_activity::Column::Token,
                    live_activity::Column::Env,
                    live_activity::Column::Closed,
                    live_activity::Column::UpdatedAt,
                ])
                .to_owned(),
            )
            .exec_without_returning(&self.conn)
            .await?;
        Ok(())
    }

    /// Notes that `key` is gone from `device`'s screen: its token is forgotten, and it is not
    /// started there again until its row is.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn close(
        &self,
        device: DeviceId,
        key: ActivityKey,
        now: Timestamp,
    ) -> Result<(), DbError> {
        live_activity::Entity::update_many()
            .col_expr(
                live_activity::Column::Token,
                Expr::value(Option::<String>::None),
            )
            .col_expr(live_activity::Column::Closed, Expr::value(true))
            .col_expr(live_activity::Column::UpdatedAt, Expr::value(millis(now)))
            .filter(live_activity::Column::DeviceId.eq(device.get()))
            .filter(live_activity::Column::ActivityKey.eq(key.to_string()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Forgets `key` on `device`: its work is over.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget(&self, device: DeviceId, key: ActivityKey) -> Result<(), DbError> {
        live_activity::Entity::delete_by_id((device.get(), key.to_string()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Forgets the activities whose row last changed before `before`: no phone shows them any
    /// more.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_before(&self, before: Timestamp) -> Result<(), DbError> {
        live_activity::Entity::delete_many()
            .filter(live_activity::Column::UpdatedAt.lt(millis(before)))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Forgets the token that starts activities on `device`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_start(&self, device: DeviceId) -> Result<(), DbError> {
        live_activity_start_token::Entity::delete_by_id(device.get())
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Forgets everything of `device`: its start token and every activity on it.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_device(&self, device: DeviceId) -> Result<(), DbError> {
        self.forget_start(device).await?;
        live_activity::Entity::delete_many()
            .filter(live_activity::Column::DeviceId.eq(device.get()))
            .exec(&self.conn)
            .await?;
        Ok(())
    }

    /// Whether any phone takes live activity pushes: it has a start token, or shows one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn any(&self) -> Result<bool, DbError> {
        if live_activity_start_token::Entity::find()
            .one(&self.conn)
            .await?
            .is_some()
        {
            return Ok(true);
        }
        Ok(live_activity::Entity::find()
            .one(&self.conn)
            .await?
            .is_some())
    }

    /// The phones that show `key` and can be pushed its updates.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn showing(&self, key: ActivityKey) -> Result<Vec<LiveActivityDevice>, DbError> {
        let rows = live_activity::Entity::find()
            .filter(live_activity::Column::ActivityKey.eq(key.to_string()))
            .order_by_asc(live_activity::Column::DeviceId)
            .all(&self.conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(|row| {
                Some(LiveActivityDevice {
                    device: DeviceId::new(row.device_id),
                    address: ApnsDevice {
                        token: row.token?,
                        env: ApnsEnv::from_wire(Some(&row.env)),
                    },
                })
            })
            .collect())
    }

    /// The phones `key` can be started on: they have a start token, no row for `key`, and fewer
    /// than `most` activities open.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn startable(
        &self,
        key: ActivityKey,
        most: usize,
    ) -> Result<Vec<LiveActivityDevice>, DbError> {
        let phones = live_activity_start_token::Entity::find()
            .order_by_asc(live_activity_start_token::Column::DeviceId)
            .all(&self.conn)
            .await?;
        let mut free = Vec::new();
        for phone in phones {
            let known = live_activity::Entity::find_by_id((phone.device_id, key.to_string()))
                .one(&self.conn)
                .await?
                .is_some();
            if known {
                continue;
            }
            let open = live_activity::Entity::find()
                .filter(live_activity::Column::DeviceId.eq(phone.device_id))
                .filter(live_activity::Column::Closed.eq(false))
                .count(&self.conn)
                .await?;
            if usize::try_from(open).unwrap_or(usize::MAX) < most {
                free.push(LiveActivityDevice {
                    device: DeviceId::new(phone.device_id),
                    address: ApnsDevice {
                        token: phone.token,
                        env: ApnsEnv::from_wire(Some(&phone.env)),
                    },
                });
            }
        }
        Ok(free)
    }

    /// Every activity some phone has a row for, each once.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn keys(&self) -> Result<Vec<ActivityKey>, DbError> {
        let keys: Vec<String> = live_activity::Entity::find()
            .select_only()
            .column(live_activity::Column::ActivityKey)
            .distinct()
            .order_by_asc(live_activity::Column::ActivityKey)
            .into_tuple()
            .all(&self.conn)
            .await?;
        Ok(keys.iter().filter_map(|key| key.parse().ok()).collect())
    }

    /// Forgets `key` on every phone that has no token for it: its work is over, and there is
    /// nothing to push there.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn forget_unreachable(&self, key: ActivityKey) -> Result<(), DbError> {
        live_activity::Entity::delete_many()
            .filter(live_activity::Column::ActivityKey.eq(key.to_string()))
            .filter(live_activity::Column::Token.is_null())
            .exec(&self.conn)
            .await?;
        Ok(())
    }
}
