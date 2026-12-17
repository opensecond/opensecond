//! The assistant's accounts: each runner's accounts and their use ([`UsageStore`], the `usage`
//! table) and the person's small choices ([`PrefStore`], the `prefs` table): the pinned
//! account, and the MCP servers and skills turned off.

use jiff::Timestamp;
use opensecond_core::account::AccountUse;
use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, DatabaseConnection, EntityTrait, QueryFilter, QueryOrder,
};

use crate::entity::{pref, usage};
use crate::time::{instant, millis};
use crate::{DbError, begin_write};

/// Keeps what each runner last said of its accounts.
#[derive(Clone, Debug)]
pub struct UsageStore {
    conn: DatabaseConnection,
}

impl UsageStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// Replaces `machine`'s accounts with `accounts` (their `machine` is taken as `machine`),
    /// received at `at`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn replace(
        &self,
        machine: &str,
        accounts: &[AccountUse],
        at: Timestamp,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        usage::Entity::delete_many()
            .filter(usage::Column::Machine.eq(machine))
            .exec(&txn)
            .await?;
        for account in accounts {
            usage::Entity::insert(to_row(machine, account, at))
                .on_conflict(
                    OnConflict::columns([usage::Column::Machine, usage::Column::Id])
                        .update_columns([
                            usage::Column::Name,
                            usage::Column::Provider,
                            usage::Column::OptIn,
                            usage::Column::At,
                        ])
                        .to_owned(),
                )
                .exec(&txn)
                .await?;
        }
        txn.commit().await?;
        Ok(())
    }

    /// Forgets account `id`: on `machine` only, or on every machine with `None`. Returns how
    /// many rows went.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_account(&self, id: &str, machine: Option<&str>) -> Result<u64, DbError> {
        let mut delete = usage::Entity::delete_many().filter(usage::Column::Id.eq(id));
        if let Some(machine) = machine {
            delete = delete.filter(usage::Column::Machine.eq(machine));
        }
        Ok(delete.exec(&self.conn).await?.rows_affected)
    }

    /// Every account, by machine, each machine's in its runner's order (the ranked ones first).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::InstantOutOfRange`] for a corrupt row.
    pub async fn all(&self) -> Result<Vec<AccountUse>, DbError> {
        let mut rows = usage::Entity::find()
            .order_by_asc(usage::Column::Machine)
            .order_by_asc(usage::Column::Id)
            .all(&self.conn)
            .await?;
        // Ranked first, lowest first; then the unranked, by id.
        rows.sort_by(|a, b| {
            a.machine
                .cmp(&b.machine)
                .then_with(|| a.rank.is_none().cmp(&b.rank.is_none()))
                .then_with(|| a.rank.cmp(&b.rank))
        });
        rows.into_iter().map(from_row).collect()
    }
}

fn to_row(machine: &str, account: &AccountUse, at: Timestamp) -> usage::ActiveModel {
    usage::ActiveModel {
        machine: Set(machine.to_owned()),
        id: Set(account.id.clone()),
        name: Set(account.name.clone()),
        provider: Set(account.provider.clone()),
        scope: Set(account.scope.clone()),
        opt_in: Set(account.opt_in),
        enabled: Set(account.enabled),
        logged_in: Set(account.logged_in),
        rank: Set(account.rank),
        email: Set(account.email.clone()),
        plan: Set(account.plan.clone()),
        used5h: Set(account.used5h),
        used7d: Set(account.used7d),
        resets5h: Set(account.resets5h.map(millis)),
        resets7d: Set(account.resets7d.map(millis)),
        limited_until: Set(account.limited_until.map(millis)),
        limited_why: Set(account.limited_why.clone()),
        checked: Set(account.checked.map(millis)),
        error: Set(account.error.clone()),
        at: Set(millis(at)),
    }
}

fn from_row(row: usage::Model) -> Result<AccountUse, DbError> {
    let when = |at: Option<i64>| at.map(instant).transpose();
    Ok(AccountUse {
        machine: row.machine,
        id: row.id,
        name: row.name,
        provider: row.provider,
        scope: row.scope,
        opt_in: row.opt_in,
        enabled: row.enabled,
        logged_in: row.logged_in,
        rank: row.rank,
        email: row.email,
        plan: row.plan,
        used5h: row.used5h,
        used7d: row.used7d,
        resets5h: when(row.resets5h)?,
        resets7d: when(row.resets7d)?,
        limited_until: when(row.limited_until)?,
        limited_why: row.limited_why,
        checked: when(row.checked)?,
        error: row.error,
    })
}

/// The keys of [`PrefStore`]'s values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum PrefKey {
    /// The MCP servers the person turned off (a JSON list of names).
    McpOff,
    /// The skills the person turned off (a JSON list of names).
    SkillsOff,
    /// The MCP servers the assistant's session had (JSON, by name).
    McpSeen,
    /// The skills the assistant's session had (JSON, by name).
    SkillsSeen,
    /// The server's own agent accounts the person removed (a JSON list of ids): left out of
    /// the configured ones from then on.
    Removed,
    /// The owner's favourite models in the composer's picker (a JSON list of instance and
    /// model ids), in the order they were starred.
    Favorites,
    /// Per-instance custom model ordering (JSON map of instance id -> ordered model ids).
    ModelOrder,
    /// Models hidden from the composer's picker (JSON list of `{ instanceId, model }`).
    HiddenModels,
    /// The owner's ceilings on access modes (JSON, rooms' and agents').
    ModePolicy,
}

impl PrefKey {
    /// The key as stored.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::McpOff => "mcpOff",
            Self::SkillsOff => "skillsOff",
            Self::McpSeen => "mcpSeen",
            Self::SkillsSeen => "skillsSeen",
            Self::Removed => "assistant-removed",
            Self::Favorites => "picker-favorites",
            Self::ModelOrder => "picker-model-order",
            Self::HiddenModels => "picker-hidden-models",
            Self::ModePolicy => "mode-policy",
        }
    }
}

/// Small text values by key.
#[derive(Clone, Debug)]
pub struct PrefStore {
    conn: DatabaseConnection,
}

impl PrefStore {
    pub(crate) fn new(conn: DatabaseConnection) -> Self {
        Self { conn }
    }

    /// `key`'s value, if it has one.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn get(&self, key: PrefKey) -> Result<Option<String>, DbError> {
        self.get_raw(key.as_str()).await
    }

    /// Sets `key` to `value`, or clears it with `None`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set(&self, key: PrefKey, value: Option<&str>) -> Result<(), DbError> {
        self.set_raw(key.as_str(), value).await
    }

    /// Reads an arbitrary preference key (used for one-time legacy migrations).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn get_raw(&self, key: &str) -> Result<Option<String>, DbError> {
        Ok(pref::Entity::find_by_id(key.to_owned())
            .one(&self.conn)
            .await?
            .map(|row| row.value))
    }

    /// Writes or clears an arbitrary preference key (used for one-time legacy migrations and tests).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn set_raw(&self, key: &str, value: Option<&str>) -> Result<(), DbError> {
        match value {
            None => {
                pref::Entity::delete_by_id(key.to_owned())
                    .exec(&self.conn)
                    .await?;
            }
            Some(value) => {
                pref::Entity::insert(pref::ActiveModel {
                    key: Set(key.to_owned()),
                    value: Set(value.to_owned()),
                })
                .on_conflict(
                    OnConflict::column(pref::Column::Key)
                        .update_column(pref::Column::Value)
                        .to_owned(),
                )
                .exec(&self.conn)
                .await?;
            }
        }
        Ok(())
    }

    /// Deletes an arbitrary preference key. Returns `true` if a row existed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_raw(&self, key: &str) -> Result<bool, DbError> {
        let res = pref::Entity::delete_by_id(key.to_owned())
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected > 0)
    }
}
