//! Narrow read-only port exposing family-room membership and push devices to Core services
//! without depending on `opensecond-plugin-family` or legacy Core family DB tables.

use std::collections::BTreeSet;
use std::fmt;

use futures_util::future::BoxFuture;
use opensecond_core::RoomId;

/// Read-only lookup port over family-room membership and registered family push devices.
///
/// Implemented by the composition root over `opensecond-plugin-family` when enabled; defaults to
/// [`NoFamilyMembership`] when the family plugin is absent or disabled.
pub trait FamilyMembership: fmt::Debug + Send + Sync {
    /// Returns the family member owning `room`, or `None` for owner rooms / when disabled.
    fn person_of(&self, room: RoomId) -> BoxFuture<'_, Result<Option<String>, String>>;

    /// Returns every room id belonging to a family member (empty when disabled).
    fn all_room_ids(&self) -> BoxFuture<'_, Result<BTreeSet<RoomId>, String>>;

    /// Returns `(token, env)` push device pairs registered for `person` (empty when disabled).
    fn devices_for<'a>(
        &'a self,
        person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, String>>;
}

/// Default no-op [`FamilyMembership`] returning `None` / empty collections.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoFamilyMembership;

impl FamilyMembership for NoFamilyMembership {
    fn person_of(&self, _room: RoomId) -> BoxFuture<'_, Result<Option<String>, String>> {
        Box::pin(async { Ok(None) })
    }

    fn all_room_ids(&self) -> BoxFuture<'_, Result<BTreeSet<RoomId>, String>> {
        Box::pin(async { Ok(BTreeSet::new()) })
    }

    fn devices_for<'a>(
        &'a self,
        _person: &'a str,
    ) -> BoxFuture<'a, Result<Vec<(String, String)>, String>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}
