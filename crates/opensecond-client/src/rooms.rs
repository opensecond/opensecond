//! Room and channel management endpoints (`PATCH /api/rooms/{id}`).

use opensecond_api::ids::RoomId;
use opensecond_api::paths;
use opensecond_api::rooms::{RoomUpdateRequest, RoomUpdateResponse};

use crate::exchange;
use crate::{Client, Error};

impl Client {
    /// Updates a top-level room or channel's name, description, Space, legacy project link, or
    /// archive state (`PATCH /api/rooms/{id}`).
    ///
    /// # Errors
    ///
    /// [`Error::Status`] 400/403/404; [`Error::SignInRequired`], the transport's and decoding
    /// errors.
    pub fn update_room(
        &self,
        id: RoomId,
        request: &RoomUpdateRequest,
    ) -> Result<RoomUpdateResponse, Error> {
        exchange::json(self.patch(&paths::room(id), request)?)
    }
}
