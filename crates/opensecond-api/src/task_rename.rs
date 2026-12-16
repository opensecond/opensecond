//! `PATCH /api/tasks/{id}`: the person renames a task, or moves it to another Space or Channel.
//! The answer is the task as the lists show it ([`Issue`](crate::tasks::Issue)), and a rename's
//! history says `Renamed: <old> → <new>`. A title that is blank or longer than [`TITLE_MAX`]
//! characters (once trimmed), a body with nothing to change, or a Space or Channel the server
//! doesn't have is 400, a task the server doesn't have 404, each with an
//! [`ErrorBody`](crate::error::ErrorBody); it needs a signed-in device.

use serde::{Deserialize, Serialize};

use crate::ids::RoomId;
use crate::task_actions::Edit;

/// The longest a title given in a rename may be, in characters.
pub const TITLE_MAX: usize = 200;

/// `PATCH /api/tasks/{id}`'s body: each field given changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct RenameTask {
    /// The new title: 1 to [`TITLE_MAX`] characters, trimmed by the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its Space: it and every task under it move there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space_id: Option<i64>,
    /// Its Channel (`null`: none); a Channel in another Space moves it to that Space too.
    #[serde(default, skip_serializing_if = "Edit::is_keep")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<RoomId>))]
    pub channel_id: Edit<RoomId>,
}
