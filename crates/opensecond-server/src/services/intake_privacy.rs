//! The owner's intake privacy policy ([`INTAKE_PRIVACY`]): reading it for the apps, and
//! replacing parts of it after validating every key and room.
//!
//! The intake router reads the setting afresh on every pass, so a saved change takes effect on
//! the next inbound chat. Logs carry counts only: chat ids and source keys can be phone numbers
//! or addresses, so they never reach a log line.

use std::collections::{BTreeMap, BTreeSet};

use opensecond_api::intake_privacy::{
    IntakePrivacyUpdate, IntakePrivacyView, MAX_ENTRIES, MAX_KEY_CHARS,
};
use opensecond_core::RoomId;
use opensecond_db::{DbError, RoomStore, SettingKey, SettingStore};
pub use opensecond_plugin_sdk::intake_privacy::{INTAKE_PRIVACY_SETTING_KEY, IntakePrivacyConfig};

/// Setting key storing per-chat/per-source privacy classifications and explicit room overrides.
pub const INTAKE_PRIVACY: SettingKey<IntakePrivacyConfig> =
    SettingKey::new(INTAKE_PRIVACY_SETTING_KEY);

/// Why a change to the intake privacy policy was refused or failed.
#[derive(Debug, thiserror::Error)]
pub enum IntakePrivacyError {
    /// The change breaks a rule (400).
    #[error("{0}")]
    Invalid(String),
    /// The database failed.
    #[error(transparent)]
    Db(#[from] DbError),
}

/// Reads and changes [`INTAKE_PRIVACY`].
#[derive(Clone, Debug)]
pub struct IntakePrivacyService {
    settings: SettingStore,
    rooms: RoomStore,
}

impl IntakePrivacyService {
    /// The service over `settings` and `rooms`.
    #[must_use]
    pub const fn new(settings: SettingStore, rooms: RoomStore) -> Self {
        Self { settings, rooms }
    }

    /// The saved policy (empty when none is saved).
    ///
    /// # Errors
    ///
    /// [`DbError`] when the setting cannot be read; the caller must not treat that as "nothing
    /// is local-only".
    pub async fn view(&self) -> Result<IntakePrivacyView, DbError> {
        let config = self
            .settings
            .get(&INTAKE_PRIVACY)
            .await?
            .unwrap_or_default();
        Ok(view_of(&config))
    }

    /// Replaces each list or map `update` gives, after checking every key and room.
    ///
    /// # Errors
    ///
    /// [`IntakePrivacyError::Invalid`] for a blank, overlong or control-character key, too many
    /// entries, a key given twice for different rooms, or a room that isn't there, is archived,
    /// or (as a local-only destination) is Main; [`IntakePrivacyError::Db`] otherwise.
    pub async fn set(
        &self,
        update: &IntakePrivacyUpdate,
    ) -> Result<IntakePrivacyView, IntakePrivacyError> {
        let chats = update
            .local_only_chats
            .as_deref()
            .map(|keys| key_set(keys, "localOnlyChats"))
            .transpose()?;
        let sources = update
            .local_only_sources
            .as_deref()
            .map(|keys| key_set(keys, "localOnlySources"))
            .transpose()?;
        let chat_overrides = update
            .chat_room_overrides
            .as_ref()
            .map(|map| key_map(map, "chatRoomOverrides"))
            .transpose()?;
        let source_overrides = update
            .source_room_overrides
            .as_ref()
            .map(|map| key_map(map, "sourceRoomOverrides"))
            .transpose()?;
        let local_rooms = match update.local_only_rooms.as_deref() {
            Some(rooms) => Some(self.local_room_set(rooms).await?),
            None => None,
        };
        for (field, map) in [
            ("chatRoomOverrides", chat_overrides.as_ref()),
            ("sourceRoomOverrides", source_overrides.as_ref()),
        ] {
            if let Some(map) = map {
                for room in map.values() {
                    self.check_room(*room, field, true).await?;
                }
            }
        }

        let saved = self
            .settings
            .update(&INTAKE_PRIVACY, IntakePrivacyConfig::default(), |config| {
                if let Some(chats) = chats {
                    config.local_only_chats = chats;
                }
                if let Some(sources) = sources {
                    config.local_only_sources = sources;
                }
                if let Some(rooms) = local_rooms {
                    config.local_only_rooms = rooms;
                }
                if let Some(map) = chat_overrides {
                    config.chat_room_overrides = map;
                }
                if let Some(map) = source_overrides {
                    config.source_room_overrides = map;
                }
                config.clone()
            })
            .await?;
        tracing::info!(
            local_only_chats = saved.local_only_chats.len(),
            local_only_sources = saved.local_only_sources.len(),
            local_only_rooms = saved.local_only_rooms.len(),
            chat_room_overrides = saved.chat_room_overrides.len(),
            source_room_overrides = saved.source_room_overrides.len(),
            "intake privacy policy changed"
        );
        Ok(view_of(&saved))
    }

    async fn local_room_set(&self, rooms: &[i64]) -> Result<BTreeSet<i64>, IntakePrivacyError> {
        if rooms.len() > MAX_ENTRIES {
            return Err(too_many("localOnlyRooms"));
        }
        let mut set = BTreeSet::new();
        for room in rooms {
            if set.insert(*room) {
                self.check_room(*room, "localOnlyRooms", false).await?;
            }
        }
        Ok(set)
    }

    async fn check_room(
        &self,
        id: i64,
        field: &str,
        main_allowed: bool,
    ) -> Result<(), IntakePrivacyError> {
        if id <= 0 {
            return Err(IntakePrivacyError::Invalid(format!(
                "{field}: room ids are positive"
            )));
        }
        let room = RoomId::new(id);
        if room == RoomId::MAIN {
            return if main_allowed {
                Ok(())
            } else {
                Err(IntakePrivacyError::Invalid(format!(
                    "{field}: Main is a cloud room and can't be local-only"
                )))
            };
        }
        match self.rooms.get(room).await? {
            Some(found) if !found.is_archived() => Ok(()),
            Some(_) => Err(IntakePrivacyError::Invalid(format!(
                "{field}: room {id} is archived"
            ))),
            None => Err(IntakePrivacyError::Invalid(format!(
                "{field}: no room {id}"
            ))),
        }
    }
}

fn view_of(config: &IntakePrivacyConfig) -> IntakePrivacyView {
    IntakePrivacyView {
        local_only_chats: config.local_only_chats.iter().cloned().collect(),
        local_only_sources: config.local_only_sources.iter().cloned().collect(),
        local_only_rooms: config.local_only_rooms.iter().copied().collect(),
        chat_room_overrides: config.chat_room_overrides.clone(),
        source_room_overrides: config.source_room_overrides.clone(),
    }
}

fn too_many(field: &str) -> IntakePrivacyError {
    IntakePrivacyError::Invalid(format!("{field}: at most {MAX_ENTRIES} entries"))
}

/// A chat or source key, trimmed and lowercased (the router matches case-insensitively).
fn key(raw: &str, field: &str) -> Result<String, IntakePrivacyError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(IntakePrivacyError::Invalid(format!(
            "{field}: keys can't be blank"
        )));
    }
    if trimmed.chars().count() > MAX_KEY_CHARS {
        return Err(IntakePrivacyError::Invalid(format!(
            "{field}: keys are at most {MAX_KEY_CHARS} characters"
        )));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(IntakePrivacyError::Invalid(format!(
            "{field}: keys can't hold control characters"
        )));
    }
    Ok(trimmed.to_lowercase())
}

fn key_set(keys: &[String], field: &str) -> Result<BTreeSet<String>, IntakePrivacyError> {
    if keys.len() > MAX_ENTRIES {
        return Err(too_many(field));
    }
    keys.iter().map(|raw| key(raw, field)).collect()
}

fn key_map(
    map: &BTreeMap<String, i64>,
    field: &str,
) -> Result<BTreeMap<String, i64>, IntakePrivacyError> {
    if map.len() > MAX_ENTRIES {
        return Err(too_many(field));
    }
    let mut out = BTreeMap::new();
    for (raw, room) in map {
        let normalized = key(raw, field)?;
        if let Some(previous) = out.insert(normalized, *room)
            && previous != *room
        {
            return Err(IntakePrivacyError::Invalid(format!(
                "{field}: one key is given twice for different rooms"
            )));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_trimmed_lowercased_and_refused_when_blank_long_or_control() {
        assert_eq!(key("  WA:Family ", "f").ok(), Some("wa:family".to_owned()));
        assert!(key("   ", "f").is_err());
        assert!(key(&"x".repeat(MAX_KEY_CHARS + 1), "f").is_err());
        assert!(key("wa:\u{0007}", "f").is_err());
    }

    #[test]
    fn a_key_given_twice_for_different_rooms_is_refused() {
        let mut map = BTreeMap::new();
        map.insert("WhatsApp".to_owned(), 2);
        map.insert("whatsapp".to_owned(), 3);
        assert!(key_map(&map, "f").is_err());

        let mut same = BTreeMap::new();
        same.insert("WhatsApp".to_owned(), 2);
        same.insert("whatsapp".to_owned(), 2);
        assert_eq!(key_map(&same, "f").ok().map(|m| m.len()), Some(1));
    }
}
