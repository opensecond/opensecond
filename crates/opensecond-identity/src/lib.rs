//! An OpenSecond machine's identity: its Ed25519 key pair, the machine id derived from the public key,
//! and the statements it signs.
//!
//! The types and their encodings are `opensecond-runtime-identity`'s; this crate binds them to opensecond's
//! protocol domain ([`OpenSecond`]): the namespace `opensecond`, which starts every prefix, and the
//! address pairing links point at.
//!
//! - [`SecretKey`] is made from the operating system's random source, or read back from its
//!   32 bytes. Its bytes are wiped when it is dropped, and its `Debug` shows only the public
//!   key.
//! - [`MachineId`] is the first 160 bits of a hash of the [`PublicKey`], as 32 lowercase base32
//!   characters: one DNS label, which the relay serves the machine at.
//! - Every signed statement has one byte encoding ([`statement`]), with a prefix of its own:
//!   [`ProbeStatement`], [`RelayAuthStatement`], [`LinkStatement`], [`UnlinkStatement`],
//!   [`RelayTicketStatement`], [`DeviceKeyStatement`], [`KeyHandoverStatement`] and
//!   [`SealedStaticStatement`]. Sealed sessions' unsigned encodings are [`sealed_prologue`],
//!   [`sealed_pair_channel`] and [`sealed_confirm`].
//! - Every value a statement signs has one spelling, and its type bounds it: [`Host`],
//!   [`LocalAddr`], [`RelayDomain`], [`MachineName`], [`ProbeKind`], [`AccountId`],
//!   [`UnixMillis`], and base64url without padding for keys, nonces and signatures.
//! - [`PairingLink`] reads and writes the pairing link.
//!
//! The formats are specified in `docs/api.md` ("Connect"), and the shared test vectors are in
//! `crates/opensecond-api/tests/fixtures/connect/`. This crate does no I/O: the server keeps the key
//! file, and the callers send and receive what is signed.
//!
//! ```
//! use opensecond_identity::{Host, Nonce, ProbeStatement, Reached, Scheme, SecretKey};
//!
//! let key = SecretKey::from_bytes(&[7; 32]);
//! let local = "192.0.2.1:18990".parse()?;
//! let statement = ProbeStatement::new(
//!     Nonce::from_bytes([1; 32]),
//!     key.machine_id(),
//!     "lan".parse()?,
//!     Reached::Direct(local),
//!     Host::normalize("192.0.2.1:18990", Scheme::Http)?,
//! );
//! let signature = key.sign(&statement);
//! assert!(key.public_key().verify(&statement, &signature).is_ok());
//! assert_eq!(key.machine_id().to_string().len(), 32);
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # Features
//!
//! - `serde`: `Serialize` and `Deserialize` for the keys, ids, nonces, signatures, names and
//!   normal forms, as their text (and [`UnixMillis`] as a number). Deserializing checks them
//!   as parsing does.

use opensecond_runtime_identity::{Namespace, ProtocolDomain, scoped};

pub use opensecond_runtime_identity::{
    AccountId, AccountIdError, Base64Bytes, CodeHash, DecodeError, Host, HostError, KeyError,
    LocalAddr, LocalAddrError, MachineName, MachineNameError, Nonce, PUBLIC_KEY_LEN,
    PairingLinkError, PairingLinkKey, ProbeKind, ProbeKindError, RandomError, Reached,
    ReachedError, RelayDomain, RelayDomainError, Role, RoleError, SEALED_ROUTE_KIND,
    SECRET_KEY_LEN, SIGNATURE_LEN, STATIC_KEY_LEN, Scheme, Signature, SignatureError, Statement,
    StaticWindowError, TicketId, TimeOutOfRange, UnixMillis, Via, ViaError,
};

/// OpenSecond's protocol domain: what tells its ids and signatures from any other protocol's.
///
/// Both values are part of the wire format (`docs/api.md`, "Connect"): changing either one
/// unpairs every device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OpenSecond {}

impl ProtocolDomain for OpenSecond {
    const NAMESPACE: Namespace = Namespace::from_static("opensecond");
    const PAIRING_BASE: &'static str = "https://opensecond.ai/pair";
}

/// Pre-rename protocol domain, kept solely to recognize databases served before the rename.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum LegacyEmberhut {}

impl ProtocolDomain for LegacyEmberhut {
    const NAMESPACE: Namespace = Namespace::from_static("emberhut");
    const PAIRING_BASE: &'static str = "https://emberhut.com/pair";
}

/// The machine id `key` produced before the rename (under the `"emberhut"` namespace).
///
/// Exists solely so the server can recognize a pre-rename database carrying the same machine
/// key and take it over under [`OpenSecond`] without requiring `--new-machine-key`.
#[must_use]
pub fn legacy_machine_id(key: &SecretKey) -> String {
    let seed = key.to_bytes();
    scoped::SecretKey::<LegacyEmberhut>::from_bytes(&seed)
        .machine_id()
        .to_string()
}

/// A machine's (or a device's) secret Ed25519 key.
pub type SecretKey = scoped::SecretKey<OpenSecond>;
/// An Ed25519 public key: the machine's, or a device's.
pub type PublicKey = scoped::PublicKey<OpenSecond>;
/// A machine's id, derived from its public key.
pub type MachineId = scoped::MachineId<OpenSecond>;
/// A public key that doesn't have the machine id it was given with.
pub type WrongKey = scoped::WrongKey<OpenSecond>;
/// `opensecond probe v1`: nonce, machine id, kind, via, local, host.
pub type ProbeStatement = scoped::ProbeStatement<OpenSecond>;
/// `opensecond relay auth v1`: relay domain, nonce, machine name, time.
pub type RelayAuthStatement = scoped::RelayAuthStatement<OpenSecond>;
/// `opensecond link v1`: account user id, relay domain, machine name, time.
pub type LinkStatement = scoped::LinkStatement<OpenSecond>;
/// `opensecond unlink v1`: machine id, relay domain, time.
pub type UnlinkStatement = scoped::UnlinkStatement<OpenSecond>;
/// `opensecond relay ticket v1`: machine id, relay domain, ticket id, expires.
pub type RelayTicketStatement = scoped::RelayTicketStatement<OpenSecond>;
/// `opensecond device key v1`: machine id, code hash.
pub type DeviceKeyStatement = scoped::DeviceKeyStatement<OpenSecond>;
/// `opensecond key handover v1`: role, old public key, new public key, time.
pub type KeyHandoverStatement = scoped::KeyHandoverStatement<OpenSecond>;
/// `opensecond sealed static v1`: role, static public key, expires.
pub type SealedStaticStatement = scoped::SealedStaticStatement<OpenSecond>;
/// A pairing link, `https://opensecond.ai/pair#…`: the machine's id, a one-time code, and routes
/// to try.
pub type PairingLink = scoped::PairingLink<OpenSecond>;

/// `opensecond sealed prologue v1`'s bytes: machine id, route kind, route host. Both sides give
/// them to Noise's `Initialize`; never signed.
///
/// `host` is the relay domain in the host normal form for `https` (lowercase, IDNA A-labels,
/// the port dropped when it is 443).
#[must_use]
pub fn sealed_prologue(machine: &MachineId, host: &Host) -> Vec<u8> {
    scoped::sealed_prologue(machine, host)
}

/// `opensecond sealed pair v1`'s bytes: CPace's channel identifier for pairing with `machine`.
#[must_use]
pub fn sealed_pair_channel(machine: &MachineId) -> Vec<u8> {
    scoped::sealed_pair_channel(machine)
}

/// `opensecond sealed confirm v1`'s bytes: role, slot (one byte), handshake hash. The input of a
/// pairing slot's confirmation tag, keyed by that slot's CPace key.
#[must_use]
pub fn sealed_confirm(role: Role, slot: u8, handshake_hash: &[u8; 32]) -> Vec<u8> {
    scoped::sealed_confirm::<OpenSecond>(role, slot, handshake_hash)
}

/// The one byte encoding of everything a machine signs, and of the machine id's hash input.
///
/// `statement(prefix, fields)` is the ASCII prefix and a `0x00` byte, then each field as a 4-byte
/// big-endian length followed by its bytes (`docs/api.md`, "Connect").
pub mod statement {
    pub use opensecond_runtime_identity::Statement;

    /// The domain-separation prefixes, one per kind of statement, as `docs/api.md` lists them.
    pub mod prefix {
        use opensecond_runtime_identity::statement::Prefixes;

        use crate::OpenSecond;

        /// The machine id's hash input: the public key. Hashed, never signed.
        pub const MACHINE_ID: &str = Prefixes::<OpenSecond>::MACHINE_ID;
        /// A probe's answer: nonce, machine id, kind, via, local, host.
        pub const PROBE: &str = Prefixes::<OpenSecond>::PROBE;
        /// The relay handshake: relay domain, nonce, machine name, time.
        pub const RELAY_AUTH: &str = Prefixes::<OpenSecond>::RELAY_AUTH;
        /// Linking a machine to an account: account user id, relay domain, machine name, time.
        pub const LINK: &str = Prefixes::<OpenSecond>::LINK;
        /// A machine leaving its account: machine id, relay domain, time.
        pub const UNLINK: &str = Prefixes::<OpenSecond>::UNLINK;
        /// A relay ticket: machine id, relay domain, ticket id, expires.
        pub const RELAY_TICKET: &str = Prefixes::<OpenSecond>::RELAY_TICKET;
        /// A device's proof of its key at pairing: machine id, code hash.
        pub const DEVICE_KEY: &str = Prefixes::<OpenSecond>::DEVICE_KEY;
        /// A key naming its successor: role, old public key, new public key, time.
        pub const KEY_HANDOVER: &str = Prefixes::<OpenSecond>::KEY_HANDOVER;
        /// A sealed session's static key: role, static key, expires.
        pub const SEALED_STATIC: &str = Prefixes::<OpenSecond>::SEALED_STATIC;
        /// A sealed session's Noise prologue: machine id, route kind, route host. Never signed.
        pub const SEALED_PROLOGUE: &str = Prefixes::<OpenSecond>::SEALED_PROLOGUE;
        /// CPace's channel identifier in sealed pairing: machine id. Never signed.
        pub const SEALED_PAIR: &str = Prefixes::<OpenSecond>::SEALED_PAIR;
        /// A sealed pairing slot's confirmation input: role, slot, handshake hash. Keyed, never
        /// signed.
        pub const SEALED_CONFIRM: &str = Prefixes::<OpenSecond>::SEALED_CONFIRM;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn legacy_machine_id_matches_pre_rename_vector() {
        let key = SecretKey::from_bytes(&[0x42; 32]);
        assert_eq!(legacy_machine_id(&key), "7sp6343zv2ybfduwtrl735tsv7ovj4yb");
        assert_eq!(
            key.machine_id().to_string(),
            "fiijqavmolzotjpojuywawepyvzaxzmo"
        );
    }
}
