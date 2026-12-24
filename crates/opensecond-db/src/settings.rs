//! Settings: one JSON value per key, read and written as the type its key names.
//!
//! An area declares its keys once, with their type, and every read and write goes through
//! them:
//!
//! ```
//! use opensecond_db::SettingKey;
//!
//! /// Whether the weekly report is on.
//! const REPORT_ON: SettingKey<bool> = SettingKey::new("reportOn");
//! # assert_eq!(REPORT_ON.name(), "reportOn");
//! ```

use std::borrow::Cow;
use std::fmt;
use std::marker::PhantomData;

use sea_orm::sea_query::OnConflict;
use sea_orm::{
    ActiveValue::Set, ColumnTrait, ConnectionTrait, DatabaseConnection, EntityTrait, QueryFilter,
    QueryOrder,
};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::entity::setting;
use crate::{DbError, begin_write};

/// A setting's key, and the type of its value.
pub struct SettingKey<T> {
    name: Cow<'static, str>,
    value: PhantomData<fn() -> T>,
}

impl<T> SettingKey<T> {
    /// The key `name`.
    #[must_use]
    pub const fn new(name: &'static str) -> Self {
        Self {
            name: Cow::Borrowed(name),
            value: PhantomData,
        }
    }

    /// A key made at run time (one per person, per machine, ...).
    #[must_use]
    pub fn named(name: String) -> Self {
        Self {
            name: Cow::Owned(name),
            value: PhantomData,
        }
    }

    /// The key as it is stored.
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl<T> Clone for SettingKey<T> {
    fn clone(&self) -> Self {
        Self {
            name: self.name.clone(),
            value: PhantomData,
        }
    }
}

impl<T> fmt::Debug for SettingKey<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SettingKey").field(&self.name).finish()
    }
}

/// The id of the machine key the database was served with (opensecond-server's, ADR 0007): the
/// server refuses to serve the database with another key, or none, unless asked to. Re-imports
/// that keep devices carry it with them.
pub const MACHINE_ID: SettingKey<String> = SettingKey::new("machineId");

/// The workspace role persisted by primary handover (`"primary"` or `"runner"`).
pub const WORKSPACE_ROLE: SettingKey<String> = SettingKey::new("workspaceRole");

/// Machine id of the current active primary when this node has been demoted to `runner`.
pub const PRIMARY_MACHINE_ID: SettingKey<String> = SettingKey::new("primaryMachineId");

/// The workspace owner's display name shown on authored messages and incident cards.
pub const OWNER_NAME: SettingKey<String> = SettingKey::new("ownerName");

/// Serialized settings for external memory sharing over `/mcp/external`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredExternalMemorySettings {
    /// Master switch; strictly `false` by default.
    #[serde(default)]
    pub external_memory_enabled: bool,
    /// Spaces explicitly opted in; strictly empty by default.
    #[serde(default)]
    pub allowed_spaces: Vec<i64>,
}

/// Persisted external memory sharing configuration (`external_memory_enabled` defaults `false`,
/// `allowed_spaces` defaults empty).
pub const EXTERNAL_MEMORY_SHARING: SettingKey<StoredExternalMemorySettings> =
    SettingKey::new("externalMemorySharing");

/// The server's own agent accounts removed from the apps (excluded from configured accounts).
pub const REMOVED_AGENT_ACCOUNTS: SettingKey<Vec<String>> = SettingKey::new("assistantRemoved");

/// Legacy hyphenated key for [`REMOVED_AGENT_ACCOUNTS`] (read fallback only).
pub const LEGACY_REMOVED_AGENT_ACCOUNTS: SettingKey<Vec<String>> =
    SettingKey::new("assistant-removed");

/// The owner's ceilings on access modes (rooms and agents).
pub const MODE_POLICY: SettingKey<opensecond_core::providers::ModePolicy> =
    SettingKey::new("modePolicy");

/// Legacy hyphenated key for [`MODE_POLICY`] (read fallback only).
pub const LEGACY_MODE_POLICY: SettingKey<opensecond_core::providers::ModePolicy> =
    SettingKey::new("mode-policy");

/// Where `room`'s execution target is kept (`roomTarget:<room>`, ADR 0038).
#[must_use]
pub fn room_target_key<T>(room: opensecond_core::RoomId) -> SettingKey<T> {
    SettingKey::named(format!("roomTarget:{room}"))
}

/// Default execution target for rooms and agent tasks inside `space` (`spaceTarget:<space>`).
#[must_use]
pub fn space_target_key<T>(space: opensecond_core::SpaceId) -> SettingKey<T> {
    SettingKey::named(format!("spaceTarget:{space}"))
}

/// Where `room`'s agent session state is kept (`agentSession:<room>`, ADR 0038).
#[must_use]
pub fn agent_session_key<T>(room: opensecond_core::RoomId) -> SettingKey<T> {
    SettingKey::named(format!("agentSession:{room}"))
}

/// Whether unattended turns on `machine` run with the room's usual mode and the workers' gate
/// instead of `dontAsk` (`hutUnattended:<machine>`, ADR 0038).
#[must_use]
pub fn hut_unattended_key(machine: &str) -> SettingKey<bool> {
    SettingKey::named(format!("hutUnattended:{machine}"))
}

/// Reads and writes settings.
#[derive(Clone, Debug)]
pub struct SettingStore {
    conn: DatabaseConnection,
    read_conn: DatabaseConnection,
}

impl SettingStore {
    pub(crate) fn new(conn: DatabaseConnection, read_conn: DatabaseConnection) -> Self {
        Self { conn, read_conn }
    }

    pub(crate) fn same_conn(conn: DatabaseConnection) -> Self {
        let read_conn = conn.clone();
        Self { conn, read_conn }
    }

    /// The value under `key`; none when it was never set, or was set to `null`.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::Setting`] when the stored value is not a `T`.
    pub async fn get<T: DeserializeOwned>(
        &self,
        key: &SettingKey<T>,
    ) -> Result<Option<T>, DbError> {
        read(&self.read_conn, key).await
    }

    /// The value under `key`, or `fallback` when there is none.
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub async fn get_or<T: DeserializeOwned>(
        &self,
        key: &SettingKey<T>,
        fallback: T,
    ) -> Result<T, DbError> {
        Ok(self.get(key).await?.unwrap_or(fallback))
    }

    /// Sets `key` to `value`, in place of what it was.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`], or [`DbError::Setting`] when `value` cannot be written as JSON.
    pub async fn set<T: Serialize>(&self, key: &SettingKey<T>, value: &T) -> Result<(), DbError> {
        write(&self.conn, key, value).await
    }

    /// Changes the value under `key` (or `fallback`, when there is none) with `change`, and
    /// returns what `change` returns, all at once: no other write to the database comes
    /// between the read and the write, so two callers taking the same thing out of a value
    /// can't both get it.
    ///
    /// # Errors
    ///
    /// As [`Self::get`] and [`Self::set`]; then nothing is changed.
    pub async fn update<T, R>(
        &self,
        key: &SettingKey<T>,
        fallback: T,
        change: impl FnOnce(&mut T) -> R,
    ) -> Result<R, DbError>
    where
        T: Serialize + DeserializeOwned,
    {
        let txn = begin_write(&self.conn).await?;
        let mut value = read(&txn, key).await?.unwrap_or(fallback);
        let changed = change(&mut value);
        write(&txn, key, &value).await?;
        txn.commit().await?;
        Ok(changed)
    }

    /// Removes `key`; `false` when it was not set.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn remove<T>(&self, key: &SettingKey<T>) -> Result<bool, DbError> {
        let removed = setting::Entity::delete_by_id(key.name())
            .exec(&self.conn)
            .await?;
        Ok(removed.rows_affected > 0)
    }

    /// Reads `key`, falling back to `legacy` when `key` is unset or `null`.
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub async fn get_with_fallback<T: DeserializeOwned>(
        &self,
        key: &SettingKey<T>,
        legacy: &SettingKey<T>,
    ) -> Result<Option<T>, DbError> {
        if let Some(value) = read(&self.read_conn, key).await? {
            return Ok(Some(value));
        }
        read(&self.read_conn, legacy).await
    }

    /// Writes `value` under `key` and deletes `legacy` in one write transaction.
    ///
    /// # Errors
    ///
    /// As [`Self::set`].
    pub async fn set_clearing_legacy<T: Serialize>(
        &self,
        key: &SettingKey<T>,
        legacy: &SettingKey<T>,
        value: &T,
    ) -> Result<(), DbError> {
        let txn = begin_write(&self.conn).await?;
        write(&txn, key, value).await?;
        setting::Entity::delete_by_id(legacy.name())
            .exec(&txn)
            .await?;
        txn.commit().await?;
        Ok(())
    }

    /// Deletes both `key` and `legacy` in one write transaction; `true` when either existed.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn remove_with_legacy<T>(
        &self,
        key: &SettingKey<T>,
        legacy: &SettingKey<T>,
    ) -> Result<bool, DbError> {
        let txn = begin_write(&self.conn).await?;
        let removed_key = setting::Entity::delete_by_id(key.name()).exec(&txn).await?;
        let removed_legacy = setting::Entity::delete_by_id(legacy.name())
            .exec(&txn)
            .await?;
        txn.commit().await?;
        Ok(removed_key.rows_affected > 0 || removed_legacy.rows_affected > 0)
    }

    /// Reads the list of removed server agent account ids (falling back to the legacy key).
    ///
    /// # Errors
    ///
    /// As [`Self::get`].
    pub async fn removed_agent_accounts(&self) -> Result<Vec<String>, DbError> {
        Ok(self
            .get_with_fallback(&REMOVED_AGENT_ACCOUNTS, &LEGACY_REMOVED_AGENT_ACCOUNTS)
            .await?
            .unwrap_or_default())
    }

    /// Lists every `(key, raw_json_value)` whose key starts with `prefix`, ordered by key.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn list_prefix(&self, prefix: &str) -> Result<Vec<(String, String)>, DbError> {
        let rows = setting::Entity::find()
            .filter(setting::Column::Key.starts_with(prefix))
            .order_by_asc(setting::Column::Key)
            .all(&self.read_conn)
            .await?;
        Ok(rows.into_iter().map(|r| (r.key, r.value)).collect())
    }

    /// Deletes every setting whose key starts with `prefix`, returning the count deleted.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`].
    pub async fn delete_prefix(&self, prefix: &str) -> Result<u64, DbError> {
        let res = setting::Entity::delete_many()
            .filter(setting::Column::Key.starts_with(prefix))
            .exec(&self.conn)
            .await?;
        Ok(res.rows_affected)
    }

    /// Reads the external memory sharing config, defaulting strictly to OFF with no Spaces.
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::Setting`].
    pub async fn external_memory_settings(
        &self,
    ) -> Result<opensecond_core::memory::external::ExternalMemorySettings, DbError> {
        let stored = self
            .get_or(
                &EXTERNAL_MEMORY_SHARING,
                StoredExternalMemorySettings::default(),
            )
            .await?;
        Ok(opensecond_core::memory::external::ExternalMemorySettings {
            external_memory_enabled: stored.external_memory_enabled,
            allowed_spaces: stored
                .allowed_spaces
                .into_iter()
                .map(opensecond_core::SpaceId::new)
                .collect(),
        }
        .normalized())
    }

    /// Persists the external memory sharing config (deduplicating and dropping invalid Space ids).
    ///
    /// # Errors
    ///
    /// [`DbError::Query`] or [`DbError::Setting`].
    pub async fn set_external_memory_settings(
        &self,
        settings: &opensecond_core::memory::external::ExternalMemorySettings,
    ) -> Result<(), DbError> {
        let normalized = settings.clone().normalized();
        let stored = StoredExternalMemorySettings {
            external_memory_enabled: normalized.external_memory_enabled,
            allowed_spaces: normalized
                .allowed_spaces
                .into_iter()
                .map(opensecond_core::SpaceId::get)
                .collect(),
        };
        self.set(&EXTERNAL_MEMORY_SHARING, &stored).await
    }
}

/// The value under `key`, read through `conn`.
async fn read<T: DeserializeOwned>(
    conn: &impl ConnectionTrait,
    key: &SettingKey<T>,
) -> Result<Option<T>, DbError> {
    let Some(row) = setting::Entity::find_by_id(key.name()).one(conn).await? else {
        return Ok(None);
    };
    let unreadable = |source| DbError::Setting {
        key: key.name().to_owned(),
        source,
    };
    let value: serde_json::Value = serde_json::from_str(&row.value).map_err(unreadable)?;
    if value.is_null() {
        return Ok(None);
    }
    serde_json::from_value(value).map(Some).map_err(unreadable)
}

/// Sets `key` to `value` through `conn`.
async fn write<T: Serialize>(
    conn: &impl ConnectionTrait,
    key: &SettingKey<T>,
    value: &T,
) -> Result<(), DbError> {
    let value = serde_json::to_string(value).map_err(|source| DbError::Setting {
        key: key.name().to_owned(),
        source,
    })?;
    setting::Entity::insert(setting::ActiveModel {
        key: Set(key.name().to_owned()),
        value: Set(value),
    })
    .on_conflict(
        OnConflict::column(setting::Column::Key)
            .update_column(setting::Column::Value)
            .to_owned(),
    )
    .exec_without_returning(conn)
    .await?;
    Ok(())
}
