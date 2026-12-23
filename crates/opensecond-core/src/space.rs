//! Spaces (ADR 0045): a container for people, agents and conversations, and the boundary for
//! membership, external access, memory and billing.
//!
//! The Personal Space ([`SpaceId::PERSONAL`]) always exists, and its home Channel is Main
//! ([`RoomId::MAIN`]): the conversation every other Channel of the Space rolls up to. The
//! conversation tree ([`crate::tree`]) is rooted at it.

use jiff::Timestamp;

use crate::ids::{RoomId, SpaceId};
use crate::wire::wire_enum;

/// The Personal Space's name, as the server makes it.
pub const PERSONAL_SPACE_NAME: &str = "Personal";

wire_enum! {
    /// What a Space is for.
    pub enum SpaceKind {
        /// The owner's own Space. There is exactly one, and it always exists.
        Personal = "personal",
        /// A Space shared with other people.
        Shared = "shared",
        /// An external agent's area, whose default Agent is that agent.
        Agent = "agent",
    }
}

/// One Space, as the server keeps it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Space {
    /// Its id.
    pub id: SpaceId,
    /// Its name.
    pub name: String,
    /// What it is for.
    pub kind: SpaceKind,
    /// Its home Channel, where its other Channels' roll-ups land (Main for the Personal Space),
    /// if it has one.
    pub home: Option<RoomId>,
    /// When it was made.
    pub created_at: Timestamp,
    /// Its short name in links and filters (`work`), when it has one.
    pub slug: Option<String>,
    /// What it is for, in the owner's words.
    pub description: Option<String>,
    /// Its colour, `#rrggbb`.
    pub accent: Option<String>,
    /// The model its rooms start on, when it names one.
    pub default_model: Option<String>,
}

impl Space {
    /// Whether this is the Personal Space.
    #[must_use]
    pub fn is_personal(&self) -> bool {
        self.id == SpaceId::PERSONAL
    }
}

/// Why creating or moving a room failed Space validation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RoomSpaceError {
    /// No Space was supplied for the room.
    #[error("every room must belong to a Space")]
    MissingSpace,
    /// The supplied Space id does not exist.
    #[error("no Space {0}")]
    UnknownSpace(SpaceId),
}

/// Validates that a room belongs to an existing Space in `valid_spaces`.
///
/// # Errors
///
/// Returns [`RoomSpaceError::MissingSpace`] when `space` is `None`, or
/// [`RoomSpaceError::UnknownSpace`] when the id is not present in `valid_spaces`.
pub fn validate_room_space(
    space: Option<SpaceId>,
    valid_spaces: &[SpaceId],
) -> Result<SpaceId, RoomSpaceError> {
    let Some(id) = space else {
        return Err(RoomSpaceError::MissingSpace);
    };
    if valid_spaces.contains(&id) {
        Ok(id)
    } else {
        Err(RoomSpaceError::UnknownSpace(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_round_trip_their_wire_words() {
        for kind in SpaceKind::ALL {
            assert_eq!(SpaceKind::parse(kind.as_str()), Some(*kind));
        }
        assert_eq!(SpaceKind::Personal.as_str(), "personal");
        assert_eq!(SpaceKind::parse("team"), None);
    }

    #[test]
    fn the_personal_space_is_known_by_its_id() {
        let space = Space {
            id: SpaceId::PERSONAL,
            name: PERSONAL_SPACE_NAME.to_owned(),
            kind: SpaceKind::Personal,
            home: Some(RoomId::MAIN),
            created_at: Timestamp::UNIX_EPOCH,
            slug: None,
            description: None,
            accent: None,
            default_model: None,
        };
        assert!(space.is_personal());
        assert!(
            !Space {
                id: SpaceId::new(2),
                ..space
            }
            .is_personal()
        );
    }

    #[test]
    fn validate_room_space_rejects_missing_or_unknown_spaces() {
        let valid = [SpaceId::PERSONAL, SpaceId::new(2)];
        assert_eq!(
            validate_room_space(Some(SpaceId::PERSONAL), &valid),
            Ok(SpaceId::PERSONAL)
        );
        assert_eq!(
            validate_room_space(Some(SpaceId::new(2)), &valid),
            Ok(SpaceId::new(2))
        );
        assert_eq!(
            validate_room_space(None, &valid),
            Err(RoomSpaceError::MissingSpace)
        );
        assert_eq!(
            validate_room_space(Some(SpaceId::new(99)), &valid),
            Err(RoomSpaceError::UnknownSpace(SpaceId::new(99)))
        );
    }
}
