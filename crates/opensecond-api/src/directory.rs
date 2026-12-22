//! The account directory's API, version 1 (`docs/directory.md`), at
//! `https://<relay domain>/v1`.
//!
//! Every route but the machine's own unlink takes an account token as
//! `Authorization: Bearer <token>`. Linking posts the machine's
//! [`SignedLink`](crate::connect::SignedLink) as it is.

use opensecond_identity::{
    KeyHandoverStatement, MachineId, MachineName, PublicKey, RelayDomain, Role, SecretKey,
    Signature, SignatureError, UnixMillis, UnlinkStatement, WrongKey,
};
use serde::{Deserialize, Serialize};

use crate::connect::MachineIdentity;
use crate::open_enum::open_enum;
use crate::serde_util::is_false;

/// `GET`: the account's machines ([`MachineList`]); `POST`: link one
/// ([`SignedLink`](crate::connect::SignedLink) as the body, a [`LinkedMachine`] back).
pub const MACHINES: &str = "/v1/machines";

/// `GET`: public discovery list of configured regional relay gateways ([`GatewayList`]).
pub const GATEWAYS: &str = "/v1/gateways";

/// `POST`: promote a new primary and demote the previous primary in one atomic handover
/// ([`PromoteRequest`] as the body, [`PromoteResponse`] back).
pub const PROMOTE: &str = "/v1/machines/promote";

/// The only origin answers allow in CORS: the web app's (ADR 0008, section 6).
pub const ALLOWED_ORIGIN: &str = "https://app.opensecond.ai";

/// `DELETE`: unlink machine `id` from the token's account (204).
#[must_use]
pub fn machine_path(id: &MachineId) -> String {
    format!("{MACHINES}/{id}")
}

/// `POST`: the machine leaves its account by itself ([`UnlinkRequest`], 204).
#[must_use]
pub fn unlink_path(id: &MachineId) -> String {
    format!("{MACHINES}/{id}/unlink")
}

/// `GET`: read the signed handover record for a demoted primary machine `id`.
#[must_use]
pub fn handover_path(id: &MachineId) -> String {
    format!("{MACHINES}/{id}/handover")
}

/// `GET /v1/machines`: the account's machines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct MachineList {
    /// The machines.
    pub machines: Vec<LinkedMachine>,
}

/// One regional relay gateway advertised by the directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GatewayInfo {
    /// The gateway's region / box identifier (matches `OPENSECOND_RELAY_BOX`).
    pub region: String,
    /// The gateway's public base URL (`https://<gateway host>`, no trailing slash).
    pub url: String,
}

/// `GET /v1/gateways`: the directory's configured regional relay gateways.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct GatewayList {
    /// Configured regional gateways, in configured order. Empty on a single-node relay.
    pub gateways: Vec<GatewayInfo>,
}

open_enum! {
    /// A linked machine's role in its account: a **Home** (or **Primary**) keeps the account's
    /// chats and tasks, and a **Device** (or **Runner**) is another computer of the same account
    /// that joined one primary. A machine linked before roles existed is a Home.
    #[derive(Default)]
    pub enum MachineRole {
        /// A Home: a standalone primary machine.
        #[default]
        Home = "home",
        /// A promoted primary server.
        Primary = "primary",
        /// A Device: works for the primary it joined.
        Device = "device",
        /// A Runner: a demoted or secondary worker attached to the active primary.
        Runner = "runner",
    }
}

impl MachineRole {
    /// Whether this role acts as an account primary (`home` or `primary`).
    #[must_use]
    pub fn is_primary(&self) -> bool {
        matches!(self, Self::Home | Self::Primary)
    }

    /// Whether this role acts as a secondary worker (`device` or `runner`).
    #[must_use]
    pub fn is_secondary(&self) -> bool {
        matches!(self, Self::Device | Self::Runner)
    }
}

/// A machine linked to the account.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "LinkedMachineWire", into = "LinkedMachineWire")]
pub struct LinkedMachine {
    /// The machine.
    pub machine: MachineIdentity,
    /// Its name.
    pub name: MachineName,
    /// Its relay route, `wss://<relay domain>/v1/sealed/<machine id>`.
    pub relay_url: String,
    /// Whether its uplink is up now.
    pub connected: bool,
    /// When its uplink last was up, if ever.
    pub last_seen: Option<UnixMillis>,
    /// When it was linked.
    pub linked_at: UnixMillis,
    /// Its role in the account.
    pub role: MachineRole,
    /// For a Device, the Home it joined: a Home of the same account.
    pub home_machine_id: Option<MachineId>,
    /// Public base URL of the regional gateway currently holding this machine's uplink
    /// (e.g. `https://eu-central.relay.opensecond.ai`), when held by a configured regional gateway.
    pub gateway_url: Option<String>,
    /// Region / box identifier of the regional gateway currently holding this machine's uplink,
    /// when held by a configured regional gateway.
    pub region: Option<String>,
}

/// A machine linked to the account.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
struct LinkedMachineWire {
    /// Its id: 32 characters of lowercase base32.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    id: MachineId,
    /// Its Ed25519 public key, base64url without padding; it must have that id.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    public_key: PublicKey,
    /// Its name: 1 to 60 characters, trimmed.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    name: MachineName,
    /// Its relay route, `wss://<relay domain>/v1/sealed/<machine id>`.
    relay_url: String,
    /// Whether its uplink is up now.
    connected: bool,
    /// When its uplink last was up, or `null` if never.
    #[cfg_attr(feature = "openapi", schema(value_type = Option<u64>))]
    last_seen: Option<UnixMillis>,
    /// When it was linked.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    linked_at: UnixMillis,
    /// Its role in the account: `home` (what a directory without roles meant) or `device`.
    #[serde(default)]
    role: MachineRole,
    /// For a Device, the id of the Home it joined; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<String>))]
    home_machine_id: Option<MachineId>,
    /// Public base URL of the regional gateway currently holding this machine's uplink; absent
    /// when offline or on a single-node relay without configured regional gateways.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    gateway_url: Option<String>,
    /// Region / box identifier currently holding this machine's uplink; absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    region: Option<String>,
}

#[cfg(feature = "openapi")]
crate::connect::schema_of_wire!(LinkedMachine, LinkedMachineWire);

impl TryFrom<LinkedMachineWire> for LinkedMachine {
    type Error = WrongKey;

    fn try_from(wire: LinkedMachineWire) -> Result<Self, Self::Error> {
        Ok(Self {
            machine: MachineIdentity::new(wire.id, wire.public_key)?,
            name: wire.name,
            relay_url: wire.relay_url,
            connected: wire.connected,
            last_seen: wire.last_seen,
            linked_at: wire.linked_at,
            role: wire.role,
            home_machine_id: wire.home_machine_id,
            gateway_url: wire.gateway_url,
            region: wire.region,
        })
    }
}

impl From<LinkedMachine> for LinkedMachineWire {
    fn from(machine: LinkedMachine) -> Self {
        Self {
            id: *machine.machine.id(),
            public_key: *machine.machine.public_key(),
            name: machine.name,
            relay_url: machine.relay_url,
            connected: machine.connected,
            last_seen: machine.last_seen,
            linked_at: machine.linked_at,
            role: machine.role,
            home_machine_id: machine.home_machine_id,
            gateway_url: machine.gateway_url,
            region: machine.region,
        }
    }
}

/// `POST /v1/machines/{id}/unlink`: the machine's own statement that it leaves its account,
/// with no account token. The signature covers `opensecond unlink v1` over the id, `relayDomain` and
/// `time`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct UnlinkRequest {
    /// The machine's public key; the id in the path must be its id.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub public_key: PublicKey,
    /// The relay's domain.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relay_domain: RelayDomain,
    /// When it was signed.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub time: UnixMillis,
    /// The machine's signature over the `opensecond unlink v1` statement.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub signature: Signature,
}

impl UnlinkRequest {
    /// The machine's request to leave its account at `relay_domain`, made at `time`.
    #[must_use]
    pub fn sign(key: &SecretKey, relay_domain: RelayDomain, time: UnixMillis) -> Self {
        let statement = UnlinkStatement::new(key.machine_id(), relay_domain, time);
        Self {
            public_key: key.public_key(),
            relay_domain: statement.relay_domain().clone(),
            time,
            signature: key.sign(&statement),
        }
    }

    /// The statement the signature covers, for the machine named in the path.
    #[must_use]
    pub fn statement(&self, id: MachineId) -> UnlinkStatement {
        UnlinkStatement::new(id, self.relay_domain.clone(), self.time)
    }

    /// Checks the request as the directory at `own_relay_domain` receives it for the machine
    /// named in the path: its relay, that the key has that id, then the signature. Freshness
    /// and replays are the directory's own checks.
    ///
    /// # Errors
    ///
    /// An [`UnlinkError`], whose [`UnlinkError::code`] is the directory's answer.
    pub fn verify(
        &self,
        id: &MachineId,
        own_relay_domain: &RelayDomain,
    ) -> Result<(), UnlinkError> {
        if &self.relay_domain != own_relay_domain {
            return Err(UnlinkError::OtherRelay);
        }
        id.check(&self.public_key)
            .map_err(|_| UnlinkError::OtherMachine)?;
        self.public_key
            .verify(&self.statement(*id), &self.signature)?;
        Ok(())
    }
}

/// Why the directory refuses a machine's own unlink, before its own checks of time and
/// replays.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum UnlinkError {
    /// It is for another relay than the directory's own.
    #[error("the unlink is for another relay")]
    OtherRelay,
    /// The key isn't the key of the machine named in the path.
    #[error("the key isn't the machine's in the path")]
    OtherMachine,
    /// The signature doesn't verify against `publicKey`.
    #[error("the unlink's signature doesn't verify")]
    Signature(#[from] SignatureError),
}

impl UnlinkError {
    /// The directory's error code for it.
    #[must_use]
    pub fn code(&self) -> DirectoryErrorCode {
        match self {
            Self::OtherRelay | Self::OtherMachine => DirectoryErrorCode::BadRequest,
            Self::Signature(_) => DirectoryErrorCode::BadSignature,
        }
    }
}

open_enum! {
    /// A refusal's `code`. Clients act on it, never on the sentence.
    pub enum DirectoryErrorCode {
        /// 400: a body that isn't JSON, or lacks a field.
        BadRequest = "bad-request",
        /// 400: a statement more than 5 minutes from the clock, or older than the machine's
        /// latest link or unlink.
        Stale = "stale",
        /// 400: a statement already accepted.
        Replayed = "replayed",
        /// 401: no token, or one that fails a check (with `signIn: true`).
        SignIn = "sign-in",
        /// 403: the statement doesn't verify against `publicKey`.
        BadSignature = "bad-signature",
        /// 403: the statement names another account than the token's.
        NotYours = "not-yours",
        /// 404: no such machine in this account (or, unlinking itself, not linked).
        NotFound = "not-found",
        /// 409: the account already has as many machines as it may link.
        AccountFull = "account-full",
        /// 409: the machine is linked to another account.
        LinkedElsewhere = "linked-elsewhere",
        /// 409: primary conflict (dual-primary split-brain prevented or source ineligible).
        PrimaryConflict = "primary-conflict",
        /// 429: too many requests; `Retry-After` says when to try again.
        Limit = "limit",
        /// 503: the account provider's keys can't be had right now; `Retry-After` says when.
        /// Never a reason to sign out.
        Unavailable = "unavailable",
    }
}

/// Every refusal of the directory: `{ "error": "<a sentence to show>", "code": "<code>" }`,
/// with `"signIn": true` on 401.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct DirectoryError {
    /// What went wrong, in words meant for a person.
    pub error: String,
    /// What went wrong, for the client to act on.
    pub code: DirectoryErrorCode,
    /// The token is missing or failed a check: sign in to the account again.
    #[serde(default, skip_serializing_if = "is_false")]
    pub sign_in: bool,
}

/// `POST /v1/machines/promote`: signed primary cutover and old-primary demotion.
///
/// Both the retiring primary and the newly promoted primary sign `opensecond key handover v1`
/// with role `machine`, old public key, new public key, and `time`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[cfg_attr(feature = "validate", derive(garde::Validate))]
pub struct PromoteRequest {
    /// The relay's domain.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub relay_domain: RelayDomain,
    /// The current primary's Ed25519 public key.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub old_public_key: PublicKey,
    /// The promoted target's Ed25519 public key.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub new_public_key: PublicKey,
    /// The promoted target's machine name.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub new_name: MachineName,
    /// Timestamp covered by both signatures, in milliseconds since the Unix epoch.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub time: UnixMillis,
    /// The current primary's signature over `opensecond key handover v1`.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub old_signature: Signature,
    /// The promoted target's counter-signature over `opensecond key handover v1`.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    #[cfg_attr(feature = "validate", garde(skip))]
    pub new_signature: Signature,
}

/// Why the directory refuses a primary promotion request before its own store checks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PromoteError {
    /// The request is for another relay than the directory's own.
    #[error("the promotion request is for another relay")]
    OtherRelay,
    /// The old and new keys are identical.
    #[error("the promoted primary must use a distinct machine key")]
    SameMachine,
    /// One of the handover signatures failed verification.
    #[error("a handover signature does not verify")]
    Signature(#[from] SignatureError),
}

impl PromoteError {
    /// The directory's error code for this refusal.
    #[must_use]
    pub fn code(&self) -> DirectoryErrorCode {
        match self {
            Self::OtherRelay | Self::SameMachine => DirectoryErrorCode::BadRequest,
            Self::Signature(_) => DirectoryErrorCode::BadSignature,
        }
    }
}

impl PromoteRequest {
    /// Builds a signed primary-promotion request from both machine keys.
    #[must_use]
    pub fn sign(
        old_key: &SecretKey,
        new_key: &SecretKey,
        new_name: MachineName,
        relay_domain: RelayDomain,
        time: UnixMillis,
    ) -> Self {
        let statement = KeyHandoverStatement::new(
            Role::Machine,
            old_key.public_key(),
            new_key.public_key(),
            time,
        );
        Self {
            relay_domain,
            old_public_key: old_key.public_key(),
            new_public_key: new_key.public_key(),
            new_name,
            time,
            old_signature: old_key.sign(&statement),
            new_signature: new_key.sign(&statement),
        }
    }

    /// Counter-signs a handover already signed by the outgoing primary.
    #[must_use]
    pub fn from_old_signature(
        old_public_key: PublicKey,
        old_signature: Signature,
        new_key: &SecretKey,
        new_name: MachineName,
        relay_domain: RelayDomain,
        time: UnixMillis,
    ) -> Self {
        let statement =
            KeyHandoverStatement::new(Role::Machine, old_public_key, new_key.public_key(), time);
        Self {
            relay_domain,
            old_public_key,
            new_public_key: new_key.public_key(),
            new_name,
            time,
            old_signature,
            new_signature: new_key.sign(&statement),
        }
    }

    /// The `opensecond key handover v1` statement signed by both keys.
    #[must_use]
    pub fn statement(&self) -> KeyHandoverStatement {
        KeyHandoverStatement::new(
            Role::Machine,
            self.old_public_key,
            self.new_public_key,
            self.time,
        )
    }

    /// Checks relay domain, key distinctness, and both handover signatures, returning
    /// `(old_machine_id, new_machine_id)`.
    ///
    /// # Errors
    ///
    /// A [`PromoteError`] explaining which verification step failed.
    pub fn verify(
        &self,
        own_relay_domain: &RelayDomain,
    ) -> Result<(MachineId, MachineId), PromoteError> {
        if &self.relay_domain != own_relay_domain {
            return Err(PromoteError::OtherRelay);
        }
        if self.old_public_key == self.new_public_key {
            return Err(PromoteError::SameMachine);
        }
        let statement = self.statement();
        self.old_public_key
            .verify(&statement, &self.old_signature)?;
        self.new_public_key
            .verify(&statement, &self.new_signature)?;
        Ok((
            self.old_public_key.machine_id(),
            self.new_public_key.machine_id(),
        ))
    }
}

/// Signed identity handover record published by the directory (`GET /v1/machines/{id}/handover`)
/// so paired mobile and desktop clients follow the account's new primary without re-pairing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PrimaryHandoverRecord {
    /// Machine id of the demoted previous primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_machine_id: MachineId,
    /// Public key of the demoted previous primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_public_key: PublicKey,
    /// Machine id of the newly promoted primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub new_machine_id: MachineId,
    /// Public key of the newly promoted primary.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub new_public_key: PublicKey,
    /// Relay endpoint URL for the new primary (`wss://<relay domain>/v1/sealed/<new id>`).
    pub new_relay_url: String,
    /// Timestamp covered by both handover signatures.
    #[cfg_attr(feature = "openapi", schema(value_type = u64))]
    pub time: UnixMillis,
    /// Old primary's signature over `opensecond key handover v1`.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub old_signature: Signature,
    /// New primary's counter-signature over `opensecond key handover v1`.
    #[cfg_attr(feature = "openapi", schema(value_type = String))]
    pub new_signature: Signature,
}

impl PrimaryHandoverRecord {
    /// Verifies that both machine ids match their keys and both signatures verify against
    /// `opensecond key handover v1`.
    ///
    /// # Errors
    ///
    /// [`SignatureError`] when either id mismatch or signature failure occurs.
    pub fn verify(&self) -> Result<(), SignatureError> {
        if self.old_machine_id != self.old_public_key.machine_id()
            || self.new_machine_id != self.new_public_key.machine_id()
        {
            return Err(SignatureError);
        }
        let statement = KeyHandoverStatement::new(
            Role::Machine,
            self.old_public_key,
            self.new_public_key,
            self.time,
        );
        self.old_public_key
            .verify(&statement, &self.old_signature)?;
        self.new_public_key
            .verify(&statement, &self.new_signature)?;
        Ok(())
    }
}

/// `POST /v1/machines/promote`: updated directory state after atomic primary cutover.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
pub struct PromoteResponse {
    /// Newly promoted primary machine.
    pub primary: LinkedMachine,
    /// Previous primary, now demoted to `runner` pointing at `primary`.
    pub demoted: LinkedMachine,
    /// Number of linked devices/runners reassigned to follow `primary`.
    pub reassigned_devices: u64,
    /// Signed identity handover record for seamless client migration.
    pub handover: PrimaryHandoverRecord,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_name_the_machine() {
        let id = SecretKey::from_bytes(&[2; 32]).machine_id();
        assert_eq!(machine_path(&id), format!("/v1/machines/{id}"));
        assert_eq!(unlink_path(&id), format!("/v1/machines/{id}/unlink"));
    }

    #[test]
    fn an_unlink_verifies_for_its_own_machine_and_relay_only() {
        let key = SecretKey::from_bytes(&[2; 32]);
        let domain: RelayDomain = "relay.example".parse().unwrap();
        let request = UnlinkRequest::sign(
            &key,
            domain.clone(),
            UnixMillis::new(1_795_561_073_000).unwrap(),
        );
        assert_eq!(request.verify(&key.machine_id(), &domain), Ok(()));
        let other = SecretKey::from_bytes(&[3; 32]).machine_id();
        assert_eq!(
            request.verify(&other, &domain),
            Err(UnlinkError::OtherMachine)
        );
        let elsewhere: RelayDomain = "other.example".parse().unwrap();
        assert_eq!(
            request.verify(&key.machine_id(), &elsewhere),
            Err(UnlinkError::OtherRelay)
        );
        assert_eq!(
            UnlinkError::OtherRelay.code(),
            DirectoryErrorCode::BadRequest
        );
    }

    #[test]
    fn promote_request_and_handover_record_verify_dual_signatures() {
        let old_key = SecretKey::from_bytes(&[10; 32]);
        let new_key = SecretKey::from_bytes(&[11; 32]);
        let domain: RelayDomain = "relay.example".parse().unwrap();
        let time = UnixMillis::new(1_795_561_073_000).unwrap();
        let name: MachineName = "Cloud primary".parse().unwrap();
        let req = PromoteRequest::sign(&old_key, &new_key, name, domain.clone(), time);
        assert_eq!(
            req.verify(&domain),
            Ok((old_key.machine_id(), new_key.machine_id()))
        );
        assert_eq!(
            handover_path(&old_key.machine_id()),
            format!("/v1/machines/{}/handover", old_key.machine_id())
        );

        let elsewhere: RelayDomain = "other.example".parse().unwrap();
        assert_eq!(req.verify(&elsewhere), Err(PromoteError::OtherRelay));

        let same = PromoteRequest::sign(
            &old_key,
            &old_key,
            "Same".parse().unwrap(),
            domain.clone(),
            time,
        );
        assert_eq!(same.verify(&domain), Err(PromoteError::SameMachine));

        let mut forged = req.clone();
        forged.new_signature = old_key.sign(&req.statement());
        assert!(matches!(
            forged.verify(&domain),
            Err(PromoteError::Signature(_))
        ));

        let record = PrimaryHandoverRecord {
            old_machine_id: old_key.machine_id(),
            old_public_key: old_key.public_key(),
            new_machine_id: new_key.machine_id(),
            new_public_key: new_key.public_key(),
            new_relay_url: format!("wss://relay.example/v1/sealed/{}", new_key.machine_id()),
            time,
            old_signature: req.old_signature,
            new_signature: req.new_signature,
        };
        assert_eq!(record.verify(), Ok(()));
        assert!(MachineRole::Primary.is_primary());
        assert!(MachineRole::Home.is_primary());
        assert!(MachineRole::Runner.is_secondary());
        assert!(MachineRole::Device.is_secondary());
    }

    #[test]
    fn gateway_list_and_optional_machine_gateway_fields_round_trip() {
        let list = GatewayList {
            gateways: vec![
                GatewayInfo {
                    region: "us-east".to_owned(),
                    url: "https://us-east.relay.example".to_owned(),
                },
                GatewayInfo {
                    region: "eu-central".to_owned(),
                    url: "https://eu-central.relay.example".to_owned(),
                },
            ],
        };
        let encoded = serde_json::to_value(&list).unwrap();
        assert_eq!(
            serde_json::from_value::<GatewayList>(encoded).unwrap(),
            list
        );

        let key = SecretKey::from_bytes(&[7; 32]);
        let time = UnixMillis::new(1_795_561_073_000).unwrap();
        let plain = LinkedMachine {
            machine: MachineIdentity::of(key.public_key()),
            name: "Primary".parse().unwrap(),
            relay_url: format!("wss://relay.example/v1/sealed/{}", key.machine_id()),
            connected: false,
            last_seen: None,
            linked_at: time,
            role: MachineRole::Home,
            home_machine_id: None,
            gateway_url: None,
            region: None,
        };
        let plain_json = serde_json::to_value(&plain).unwrap();
        assert!(plain_json.get("gatewayUrl").is_none());
        assert!(plain_json.get("region").is_none());
        assert_eq!(
            serde_json::from_value::<LinkedMachine>(plain_json).unwrap(),
            plain
        );

        let regional = LinkedMachine {
            relay_url: format!(
                "wss://eu-central.relay.example/v1/sealed/{}",
                key.machine_id()
            ),
            connected: true,
            last_seen: Some(time),
            gateway_url: Some("https://eu-central.relay.example".to_owned()),
            region: Some("eu-central".to_owned()),
            ..plain
        };
        let regional_json = serde_json::to_value(&regional).unwrap();
        assert_eq!(
            regional_json["gatewayUrl"],
            "https://eu-central.relay.example"
        );
        assert_eq!(regional_json["region"], "eu-central");
        assert_eq!(
            serde_json::from_value::<LinkedMachine>(regional_json).unwrap(),
            regional
        );
    }
}
