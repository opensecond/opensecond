//! Sealed sessions (`docs/sealed.md`): the versions spoken, and the routes a pairing session is
//! served: the two where a device pairs through the relay with CPace and never sends the code,
//! and the one where a device of the machine's own account pairs with no code at all.
//!
//! The session itself (the Noise handshake, records, CPace) is `opensecond-sealed`'s; this module
//! has only what crosses the contract inside a session as JSON.

use serde::{Deserialize, Serialize};

use opensecond_identity::Base64Bytes;

use crate::ids::InstallId;

/// The sealed versions this build speaks, ascending: the route list's `sealed`.
pub const VERSIONS: &[u8] = &[1];

/// The number of slots in a sealed pairing attempt: one per outstanding code, at most four.
pub const SLOTS: usize = 4;

/// `POST`: a pairing session's CPace shares ([`PairStart`], [`PairStartAnswer`]).
pub const PAIR_START: &str = "/api/auth/pair/sealed/start";
/// `POST`: a pairing session's slot and confirmation ([`PairFinish`]), answered with
/// [`crate::auth::AuthReply`], `machine` and `ticket` included.
pub const PAIR_FINISH: &str = "/api/auth/pair/sealed/finish";

/// `POST`: a pairing session's account join ([`AccountJoin`], [`AccountJoinAnswer`]): a device
/// signed in to the machine's account pairs with no code. A client needs only this machine to
/// be a Home of the account; a computer that brings its runner must also be linked in the
/// directory as a Device of this machine. Only a machine linked to an account serves it.
pub const PAIR_ACCOUNT: &str = "/api/auth/pair/sealed/account";

/// A CPace share: a ristretto255 element's 32-byte encoding.
pub type Share = Base64Bytes<32>;
/// A slot's confirmation tag: HMAC-SHA-256, 32 bytes.
pub type Confirm = Base64Bytes<32>;

/// `POST /api/auth/pair/sealed/start`: the device's share for each slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PairStart {
    /// Four shares (`Ya`), base64url, one per slot.
    #[cfg_attr(feature = "openapi", schema(value_type = [String; 4]))]
    pub shares: [Share; SLOTS],
}

/// The 200 answer to [`PairStart`]: the machine's share and confirmation tag for each slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PairStartAnswer {
    /// Always true on a 200.
    pub ok: bool,
    /// 200.
    pub status: u16,
    /// Four shares (`Yb`), base64url, one per slot.
    #[cfg_attr(feature = "openapi", schema(value_type = [String; 4]))]
    pub shares: [Share; SLOTS],
    /// Four of the machine's confirmation tags, one per slot.
    #[cfg_attr(feature = "openapi", schema(value_type = [String; 4]))]
    pub confirms: [Confirm; SLOTS],
}

/// `POST /api/auth/pair/sealed/finish`: the slot whose tag verified, the device's own tag for
/// it, and the device's description, read as in [`crate::auth::PairRequest`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PairFinish {
    /// The slot: 0 to 3.
    #[cfg_attr(feature = "validate", garde(range(max = 3)))]
    pub slot: u8,
    /// The device's confirmation tag for the slot.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub confirm: Confirm,
    /// This installation, as in pairing.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub install: Option<InstallId>,
    /// The device's name, as in pairing: at most 60 UTF-16 units.
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    #[cfg_attr(feature = "validate", garde(length(utf16, max = 60)))]
    pub name: String,
    /// The kind of device, as in pairing: at most 40 UTF-16 units.
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    #[cfg_attr(feature = "validate", garde(length(utf16, max = 40)))]
    pub model: String,
    /// Client platform tag (`ios`, `android`, `macos`, `windows`, `linux`, `web`), if reported.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 24)))]
    pub platform: Option<String>,
}

/// `POST /api/auth/pair/sealed/account`: the account token of the computer that joins, and the
/// device's description, read as in [`crate::auth::PairRequest`].
///
/// The machine asks the account directory for the token's machines and takes the join when it
/// is there as a Home. With no `runner` (a client: a phone, or a desktop app's chats) that is
/// all: the client is never listed in the directory, and takes none of the account's machine
/// places. With a `runner`, the session's device (whose id is its identity key's) must be there
/// too, as a Device that joined this machine. The token goes no further, and the machine keeps
/// none of it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct AccountJoin {
    /// The account token (`Authorization: Bearer` for the directory): 1 to 8192 characters.
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::not_blank), length(chars, max = 8192))
    )]
    pub account_token: String,
    /// This installation, as in pairing.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub install: Option<InstallId>,
    /// The device's name, as in pairing: at most 60 UTF-16 units.
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    #[cfg_attr(feature = "validate", garde(length(utf16, max = 60)))]
    pub name: String,
    /// The kind of device, as in pairing: at most 40 UTF-16 units.
    #[serde(default, deserialize_with = "crate::serde_util::null_as_default")]
    #[cfg_attr(feature = "validate", garde(length(utf16, max = 40)))]
    pub model: String,
    /// Client platform tag (`ios`, `android`, `macos`, `windows`, `linux`, `web`), if reported.
    #[serde(
        default,
        deserialize_with = "crate::serde_util::empty_as_none",
        skip_serializing_if = "Option::is_none"
    )]
    #[cfg_attr(feature = "validate", garde(length(chars, max = 24)))]
    pub platform: Option<String>,
    /// The device's runner, to pair in the same step: it dials out only, through the device's
    /// sealed sessions. Absent for a client, which the account alone vouches for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "validate", garde(dive))]
    pub runner: Option<JoiningRunner>,
}

// Its `Debug` leaves the token out.
impl std::fmt::Debug for AccountJoin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountJoin")
            .field("install", &self.install)
            .field("name", &self.name)
            .field("model", &self.model)
            .field("platform", &self.platform)
            .field("runner", &self.runner)
            .finish_non_exhaustive()
    }
}

/// The runner an [`AccountJoin`] pairs, as [`crate::runner::pairing::PairRunner`] describes
/// one, with no code and no address of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct JoiningRunner {
    /// The name it asks for ([`crate::runner::pairing::is_runner_name`]).
    #[cfg_attr(feature = "validate", garde(custom(crate::rules::runner_name)))]
    pub name: String,
    /// Its machine in words, on one line, at most 60 characters.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(
        feature = "validate",
        garde(custom(crate::rules::one_line_opt), length(chars, max = 60))
    )]
    pub place: Option<String>,
    /// Its system, on one line, 1 to 40 characters.
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(chars, max = 40)
        )
    )]
    pub platform: String,
    /// Its own version, on one line, 1 to 40 characters.
    #[cfg_attr(
        feature = "validate",
        garde(
            custom(crate::rules::not_blank),
            custom(crate::rules::one_line),
            length(chars, max = 40)
        )
    )]
    pub version: String,
}

/// The 200 answer to [`AccountJoin`]: the device's session (pairing's answer, `machine` and
/// `ticket` included), and the runner's name and token when one was asked for. The session
/// becomes the new row's device session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct AccountJoinAnswer {
    /// The device's session.
    pub device: crate::auth::AuthReply,
    /// The runner, as `POST /api/runner/pair` answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runner: Option<crate::runner::pairing::PairedRunner>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_start_has_four_shares() {
        let share = Base64Bytes::new([1; 32]);
        let json = serde_json::json!({ "shares": [share, share, share, share] });
        let start: PairStart = serde_json::from_value(json).unwrap();
        assert_eq!(start.shares, [share; SLOTS]);
        let three = serde_json::json!({ "shares": [share, share, share] });
        assert!(serde_json::from_value::<PairStart>(three).is_err());
    }

    #[test]
    fn a_join_keeps_its_token_out_of_debug_and_reads_without_a_runner() {
        let json = serde_json::json!({
            "accountToken": "secret-token", "install": "", "name": "Laptop", "model": "linux"
        });
        let join: AccountJoin = serde_json::from_value(json).unwrap();
        assert_eq!((join.install.as_ref(), join.runner.as_ref()), (None, None));
        assert!(!format!("{join:?}").contains("secret-token"));
    }

    #[test]
    fn a_finish_reads_like_pairing() {
        let json = serde_json::json!({
            "slot": 0, "confirm": Base64Bytes::new([2; 32]), "install": "", "name": null,
            "model": "linux"
        });
        let finish: PairFinish = serde_json::from_value(json).unwrap();
        assert_eq!(
            (finish.slot, finish.install, finish.name.as_str()),
            (0, None, "")
        );
    }
}
