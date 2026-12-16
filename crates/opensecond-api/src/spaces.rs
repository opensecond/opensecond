//! `/api/spaces` (ADR 0045 and 0046): the owner's Spaces. The Personal Space always exists and
//! cannot be deleted.

use serde::{Deserialize, Serialize};

use crate::time::Timestamp;

/// One Space.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SpaceView {
    /// Its id (1 is the Personal Space).
    pub id: i64,
    /// Its name.
    pub name: String,
    /// What it is for: `personal`, `shared` or `agent`.
    pub kind: String,
    /// Whether it is the Personal Space, which cannot be deleted.
    pub personal: bool,
    /// Its short name in links and filters (`work`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slug: Option<String>,
    /// What it is for, in the owner's words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accent: Option<String>,
    /// The model its rooms start on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Its home Channel's room, when it has one (Main for the Personal Space).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<i64>,
    /// When it was made.
    pub created_at: Timestamp,
}

/// `GET /api/spaces`: every Space, the Personal Space first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct SpacesPage {
    /// The Spaces.
    pub spaces: Vec<SpaceView>,
}

/// `POST /api/spaces`: a new shared Space.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpaceWrite {
    /// Its name, 1 to 80 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, min = 1, max = 80))
    )]
    pub name: String,
    /// Its short name: lowercase letters, digits and `-`, up to 40.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::slug_opt)))]
    pub slug: Option<String>,
    /// What it is for, up to 500 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 500))))]
    pub description: Option<String>,
    /// Its colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::accent_opt)))]
    pub accent: Option<String>,
    /// The model its rooms start on, up to 120 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(min = 1, max = 120))))]
    pub default_model: Option<String>,
}

/// `PATCH /api/spaces/{id}`: each field given replaces the Space's; an empty string clears an
/// optional one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct SpacePatch {
    /// Its name, 1 to 80 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, min = 1, max = 80))))]
    pub name: Option<String>,
    /// Its short name (empty: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::slug_opt)))]
    pub slug: Option<String>,
    /// What it is for (empty: nothing).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(chars, max = 500))))]
    pub description: Option<String>,
    /// Its colour, `#rrggbb` (empty: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::accent_opt)))]
    pub accent: Option<String>,
    /// The model its rooms start on (empty: none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(inner(length(max = 120))))]
    pub default_model: Option<String>,
}
