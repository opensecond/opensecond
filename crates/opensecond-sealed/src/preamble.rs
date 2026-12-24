//! Preambles and versions (`docs/sealed.md`, "Preambles" and "Versioning").

/// The four bytes every preamble starts with: `embh`.
pub const MAGIC: [u8; 4] = *b"embh";

/// Version 1: `Noise_XX_25519_ChaChaPoly_SHA256`.
pub const VERSION_XX: u8 = 1;
/// Version 2: `Noise_IK_25519_ChaChaPoly_SHA256` with 0-RTT early data.
pub const VERSION_IK: u8 = 2;

/// The versions this build speaks, ascending.
pub const SPEAKS: &[u8] = &[VERSION_XX, VERSION_IK];

/// The device's preamble, offering `version`.
#[must_use]
pub const fn device_preamble(version: u8) -> [u8; 5] {
    [MAGIC[0], MAGIC[1], MAGIC[2], MAGIC[3], version]
}

/// The machine's refusal: `embh`, `00`, then the versions it speaks, counted.
/// At most 255 versions are listed.
#[must_use]
pub fn refusal(speaks: &[u8]) -> Vec<u8> {
    let speaks = &speaks[..speaks.len().min(255)];
    let mut out = MAGIC.to_vec();
    out.push(0);
    out.push(u8::try_from(speaks.len()).unwrap_or(u8::MAX));
    out.extend_from_slice(speaks);
    out
}

/// No version the device may offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("no sealed version both sides speak, at or above this machine's floor")]
pub struct VersionError;

/// The version a device offers a machine: the highest it speaks that the machine's route list
/// names; without a list (a relay route from a pairing link or the account's list), the highest
/// it speaks. Never one below `floor`, the highest version the machine has proved it speaks.
///
/// # Errors
///
/// [`VersionError`] when there is none.
pub fn offer(speaks: &[u8], listed: Option<&[u8]>, floor: Option<u8>) -> Result<u8, VersionError> {
    speaks
        .iter()
        .copied()
        .filter(|version| listed.is_none_or(|list| list.contains(version)))
        .filter(|version| floor.is_none_or(|floor| *version >= floor))
        .max()
        .ok_or(VersionError)
}

/// The version a device offers, restricting `Noise_IK` to sessions where the device pins the
/// machine's X25519 static key (`allow_ik`).
///
/// # Errors
///
/// [`VersionError`] when there is none.
pub fn offer_for_mode(
    speaks: &[u8],
    listed: Option<&[u8]>,
    floor: Option<u8>,
    allow_ik: bool,
) -> Result<u8, VersionError> {
    if allow_ik {
        return offer(speaks, listed, floor);
    }
    let filtered: Vec<u8> = speaks
        .iter()
        .copied()
        .filter(|version| *version != VERSION_IK)
        .collect();
    offer(&filtered, listed, floor)
}

/// The version a device tries once more after a refusal that named `machine_speaks`: the
/// highest both speak, unless it is below `floor` (a refusal never moves the floor down, so a
/// forged one can't).
///
/// # Errors
///
/// [`VersionError`] when there is none.
pub fn after_refusal(
    speaks: &[u8],
    machine_speaks: &[u8],
    floor: Option<u8>,
) -> Result<u8, VersionError> {
    offer(speaks, Some(machine_speaks), floor)
}

/// What a machine's preamble said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MachinePreamble {
    /// It speaks the version offered.
    Speaks(u8),
    /// It doesn't, and speaks these.
    Refused(Vec<u8>),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_offers_the_highest_version_the_list_and_floor_allow() {
        assert_eq!(offer(&[1, 2], Some(&[1]), None), Ok(1));
        assert_eq!(offer(&[1, 2], None, None), Ok(2));
        assert_eq!(offer(&[1, 2], Some(&[1, 2, 3]), Some(1)), Ok(2));
        assert_eq!(offer(&[1], Some(&[2]), None), Err(VersionError));
        assert_eq!(
            after_refusal(&[1, 2], &[1], Some(2)),
            Err(VersionError),
            "a refusal can't move a device below its floor"
        );
        assert_eq!(after_refusal(&[1, 2], &[1], Some(1)), Ok(1));
    }

    #[test]
    fn preambles_are_five_bytes_and_refusals_list_versions() {
        assert_eq!(device_preamble(1), [0x65, 0x6d, 0x62, 0x68, 0x01]);
        assert_eq!(refusal(&[1, 2]), [0x65, 0x6d, 0x62, 0x68, 0, 2, 1, 2]);
    }
}
