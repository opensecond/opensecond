//! Pure domain rules for sealed workspace export/restore tickets, domain-separated
//! ephemeral transfer keys, constant-time single-use redemption, and manifest digest checks.
//!
//! No filesystem or network I/O lives here; callers supply [`crate::Clock`] timestamps and
//! [`RandomSource`] entropy.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{SignedDuration, Timestamp};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

use crate::random::{self, RandomError, RandomSource};

/// Prefix of every workspace transfer code (`oswt_<base64url>`).
pub const TRANSFER_CODE_PREFIX: &str = "oswt_";

/// Default ticket TTL in seconds (10 minutes).
pub const DEFAULT_TTL_SECS: u64 = 600;

/// Minimum ticket TTL in seconds.
pub const MIN_TTL_SECS: u64 = 60;

/// Maximum ticket TTL in seconds.
pub const MAX_TTL_SECS: u64 = 3_600;

/// Maximum number of active tickets held in memory at once.
pub const MAX_ACTIVE_TICKETS: usize = 64;

/// Data directory entries archived alongside the SQLite database during backups and transfers.
pub const DATA_ENTRIES: &[&str] = &["uploads", "files", "context", "calls", "browser", "mac"];

/// Database snapshot filename inside workspace backup and transfer archives.
pub const DATABASE_MEMBER: &str = "opensecond.db";

/// Machine identity key filename beside the database.
pub const MACHINE_KEY: &str = "machine.key";

const KEY_DOMAIN: &[u8] = b"opensecond-workspace-transfer-aead-v1\0";
const REDEEM_DOMAIN: &[u8] = b"opensecond-workspace-transfer-redeem-v1\0";
const HANDOVER_DOMAIN: &[u8] = b"opensecond-workspace-transfer-handover-v1\0";
const DEMOTE_DOMAIN: &[u8] = b"opensecond-workspace-transfer-demote-v1\0";
const FINGERPRINT_DOMAIN: &[u8] = b"opensecond-workspace-transfer-fp-v1\0";
const HASH_DOMAIN: &[u8] = b"opensecond-workspace-token-hash-v1\0";
const MANIFEST_DOMAIN: &[u8] = b"opensecond-workspace-manifest-v1\n";

/// Errors while minting, parsing, or validating a workspace transfer code.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TransferCodeError {
    /// Failed to obtain OS randomness for a new ticket.
    #[error("could not generate transfer ticket entropy")]
    Random(String),
    /// Requested TTL is outside `[MIN_TTL_SECS, MAX_TTL_SECS]`.
    #[error("transfer code TTL must be between {MIN_TTL_SECS} and {MAX_TTL_SECS} seconds")]
    InvalidTtl,
    /// Too many un-expired tickets are active simultaneously.
    #[error("too many active workspace transfer tickets; wait for existing tickets to expire")]
    TooManyActive,
    /// Transfer code does not match the `oswt_<43 base64url chars>` format.
    #[error("malformed workspace transfer code")]
    MalformedCode,
    /// Token string is not valid 32-byte base64url material.
    #[error("malformed workspace transfer token")]
    MalformedToken,
    /// `--join-primary` specification is missing a source server URL.
    #[error("source URL is required alongside the transfer code")]
    MissingSourceUrl,
}

impl From<RandomError> for TransferCodeError {
    fn from(error: RandomError) -> Self {
        Self::Random(error.to_string())
    }
}

/// Errors when redeeming a single-use transfer, handover, or demotion token.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum TicketError {
    /// Token does not match any active or recently spent ticket.
    #[error("invalid transfer ticket")]
    Invalid,
    /// Ticket existed but passed its expiration timestamp.
    #[error("transfer ticket has expired")]
    Expired,
    /// Ticket was already redeemed (replay rejected).
    #[error("transfer ticket has already been used")]
    AlreadyUsed,
}

/// Domain-separated cryptographic material derived deterministically from one transfer code.
///
/// The source server never receives `transfer_key` over the wire during `POST /api/workspace/export`:
/// the target sends only `redeem_token`, and uses `transfer_key` locally to AEAD-decrypt the
/// returned bundle.
#[derive(Clone)]
pub struct DerivedTransferMaterial {
    /// 256-bit AEAD key used to encrypt and decrypt the workspace archive.
    pub transfer_key: Zeroizing<[u8; 32]>,
    /// Single-use authentication token sent to `POST /api/workspace/export`.
    pub redeem_token: Zeroizing<[u8; 32]>,
    /// Single-use authorization token sent to `POST /api/workspace/handover` (`action=sign`).
    pub handover_token: Zeroizing<[u8; 32]>,
    /// Single-use authorization token sent to `POST /api/workspace/handover` (`action=demote`).
    pub demote_token: Zeroizing<[u8; 32]>,
    /// 16 lowercase hex characters identifying `transfer_key` without revealing it.
    pub fingerprint: String,
}

impl fmt::Debug for DerivedTransferMaterial {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DerivedTransferMaterial")
            .field("transfer_key", &"..")
            .field("redeem_token", &"..")
            .field("handover_token", &"..")
            .field("demote_token", &"..")
            .field("fingerprint", &self.fingerprint)
            .finish()
    }
}

/// Result returned when [`TicketRegistry::mint`] creates a new single-use transfer ticket.
#[derive(Clone)]
pub struct MintedTicket {
    /// Complete transfer code (`oswt_...`) handed to the operator/target.
    pub code: Zeroizing<String>,
    /// Timestamp when the ticket expires.
    pub expires_at: Timestamp,
    /// 16 lowercase hex characters identifying the bound ephemeral AEAD key.
    pub fingerprint: String,
    /// Whether exports under this ticket include `machine.key`.
    pub include_machine_key: bool,
}

impl fmt::Debug for MintedTicket {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MintedTicket")
            .field("code", &"..")
            .field("expires_at", &self.expires_at)
            .field("fingerprint", &self.fingerprint)
            .field("include_machine_key", &self.include_machine_key)
            .finish()
    }
}

/// Payload authorized by a successful [`TicketRegistry::redeem_export`] call.
pub struct RedeemedExport {
    /// Ephemeral 256-bit AEAD key moved out of the registry so it cannot be reused.
    pub transfer_key: Zeroizing<[u8; 32]>,
    /// Key confirmation fingerprint.
    pub fingerprint: String,
    /// Whether `machine.key` may be bundled into the exported archive.
    pub include_machine_key: bool,
}

impl fmt::Debug for RedeemedExport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedeemedExport")
            .field("transfer_key", &"..")
            .field("fingerprint", &self.fingerprint)
            .field("include_machine_key", &self.include_machine_key)
            .finish()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum UseState {
    Unused,
    Used,
}

#[derive(Clone)]
struct StoredTicket {
    redeem_token_hash: [u8; 32],
    handover_token_hash: [u8; 32],
    demote_token_hash: [u8; 32],
    transfer_key: Option<Zeroizing<[u8; 32]>>,
    fingerprint: String,
    include_machine_key: bool,
    expires_at: Timestamp,
    export: UseState,
    handover: UseState,
    demote: UseState,
}

/// In-memory registry of short-lived, single-use workspace transfer tickets.
///
/// Spent tokens remain tracked until `expires_at` so replay attempts are explicitly rejected
/// with [`TicketError::AlreadyUsed`] rather than silently treated as unknown. All token
/// comparisons scan all stored slots in constant time (`subtle::ConstantTimeEq`).
#[derive(Default)]
pub struct TicketRegistry {
    tickets: Vec<StoredTicket>,
}

impl fmt::Debug for TicketRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TicketRegistry")
            .field("active_tickets", &self.tickets.len())
            .finish()
    }
}

impl TicketRegistry {
    /// Creates an empty ticket registry.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of currently stored un-expired tickets.
    #[must_use]
    pub fn len(&self) -> usize {
        self.tickets.len()
    }

    /// Whether no tickets are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.tickets.is_empty()
    }

    /// Prunes tickets whose TTL has elapsed at `now`.
    pub fn prune_expired(&mut self, now: Timestamp) {
        self.tickets.retain(|ticket| now <= ticket.expires_at);
    }

    /// Mints a new transfer ticket valid for `ttl_secs` starting at `now`.
    ///
    /// # Errors
    ///
    /// [`TransferCodeError::InvalidTtl`], [`TransferCodeError::TooManyActive`], or
    /// [`TransferCodeError::Random`].
    pub fn mint(
        &mut self,
        random: &dyn RandomSource,
        now: Timestamp,
        ttl_secs: u64,
        include_machine_key: bool,
    ) -> Result<MintedTicket, TransferCodeError> {
        if !(MIN_TTL_SECS..=MAX_TTL_SECS).contains(&ttl_secs) {
            return Err(TransferCodeError::InvalidTtl);
        }
        self.prune_expired(now);
        if self.tickets.len() >= MAX_ACTIVE_TICKETS {
            if let Some(done_idx) = self.tickets.iter().position(|t| {
                t.export == UseState::Used
                    && t.handover == UseState::Used
                    && t.demote == UseState::Used
            }) {
                self.tickets.remove(done_idx);
            } else {
                return Err(TransferCodeError::TooManyActive);
            }
        }
        let secret = Zeroizing::new(random::bytes::<32>(random)?);
        let derived = derive_from_master(&secret);
        let ttl = i64::try_from(ttl_secs).unwrap_or(i64::MAX);
        let expires_at = now + SignedDuration::from_secs(ttl);
        let code = Zeroizing::new(format!(
            "{TRANSFER_CODE_PREFIX}{}",
            URL_SAFE_NO_PAD.encode(secret.as_slice())
        ));
        let stored = StoredTicket {
            redeem_token_hash: hash_token(&derived.redeem_token),
            handover_token_hash: hash_token(&derived.handover_token),
            demote_token_hash: hash_token(&derived.demote_token),
            transfer_key: Some(derived.transfer_key),
            fingerprint: derived.fingerprint.clone(),
            include_machine_key,
            expires_at,
            export: UseState::Unused,
            handover: UseState::Unused,
            demote: UseState::Unused,
        };
        self.tickets.push(stored);
        Ok(MintedTicket {
            code,
            expires_at,
            fingerprint: derived.fingerprint,
            include_machine_key,
        })
    }

    /// Validates `redeem_token` in constant time across all stored tickets, rejecting expired
    /// or replayed tokens, and returns the ephemeral transfer key once.
    ///
    /// # Errors
    ///
    /// [`TicketError::Invalid`], [`TicketError::Expired`], or [`TicketError::AlreadyUsed`].
    pub fn redeem_export(
        &mut self,
        redeem_token: &[u8; 32],
        now: Timestamp,
    ) -> Result<RedeemedExport, TicketError> {
        let target_hash = hash_token(redeem_token);
        let mut matched: Option<usize> = None;
        for (idx, ticket) in self.tickets.iter().enumerate() {
            if bool::from(ticket.redeem_token_hash.ct_eq(&target_hash)) {
                matched = Some(idx);
            }
        }
        let Some(idx) = matched else {
            return Err(TicketError::Invalid);
        };
        let ticket = &mut self.tickets[idx];
        if now > ticket.expires_at {
            return Err(TicketError::Expired);
        }
        if ticket.export == UseState::Used {
            return Err(TicketError::AlreadyUsed);
        }
        ticket.export = UseState::Used;
        let transfer_key = ticket.transfer_key.take().ok_or(TicketError::AlreadyUsed)?;
        Ok(RedeemedExport {
            transfer_key,
            fingerprint: ticket.fingerprint.clone(),
            include_machine_key: ticket.include_machine_key,
        })
    }

    /// Validates and consumes the single-use `handover_token` in constant time.
    ///
    /// # Errors
    ///
    /// [`TicketError::Invalid`], [`TicketError::Expired`], or [`TicketError::AlreadyUsed`].
    pub fn redeem_handover(
        &mut self,
        handover_token: &[u8; 32],
        now: Timestamp,
    ) -> Result<(), TicketError> {
        let target_hash = hash_token(handover_token);
        let mut matched: Option<usize> = None;
        for (idx, ticket) in self.tickets.iter().enumerate() {
            if bool::from(ticket.handover_token_hash.ct_eq(&target_hash)) {
                matched = Some(idx);
            }
        }
        let Some(idx) = matched else {
            return Err(TicketError::Invalid);
        };
        let ticket = &mut self.tickets[idx];
        if now > ticket.expires_at {
            return Err(TicketError::Expired);
        }
        if ticket.handover == UseState::Used {
            return Err(TicketError::AlreadyUsed);
        }
        ticket.handover = UseState::Used;
        Ok(())
    }

    /// Validates and consumes the single-use `demote_token` in constant time.
    ///
    /// # Errors
    ///
    /// [`TicketError::Invalid`], [`TicketError::Expired`], or [`TicketError::AlreadyUsed`].
    pub fn redeem_demote(
        &mut self,
        demote_token: &[u8; 32],
        now: Timestamp,
    ) -> Result<(), TicketError> {
        let target_hash = hash_token(demote_token);
        let mut matched: Option<usize> = None;
        for (idx, ticket) in self.tickets.iter().enumerate() {
            if bool::from(ticket.demote_token_hash.ct_eq(&target_hash)) {
                matched = Some(idx);
            }
        }
        let Some(idx) = matched else {
            return Err(TicketError::Invalid);
        };
        let ticket = &mut self.tickets[idx];
        if now > ticket.expires_at {
            return Err(TicketError::Expired);
        }
        if ticket.demote == UseState::Used {
            return Err(TicketError::AlreadyUsed);
        }
        ticket.demote = UseState::Used;
        Ok(())
    }
}

/// Parses a workspace transfer code (`oswt_<base64url>`) and derives its domain-separated
/// transfer key, redeem/handover/demote tokens, and key fingerprint.
///
/// # Errors
///
/// [`TransferCodeError::MalformedCode`] if the prefix or 32-byte payload is invalid.
pub fn parse_transfer_code(raw: &str) -> Result<DerivedTransferMaterial, TransferCodeError> {
    let trimmed = raw.trim();
    let encoded = trimmed
        .strip_prefix(TRANSFER_CODE_PREFIX)
        .ok_or(TransferCodeError::MalformedCode)?;
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(encoded)
            .map_err(|_| TransferCodeError::MalformedCode)?,
    );
    if decoded.len() != 32 {
        return Err(TransferCodeError::MalformedCode);
    }
    let mut master = Zeroizing::new([0_u8; 32]);
    master.copy_from_slice(&decoded);
    Ok(derive_from_master(&master))
}

/// Parses either a bare `oswt_...` code (requiring `fallback_url`) or a `<url>#oswt_...`
/// join specification into `(source_url, code)`.
///
/// # Errors
///
/// [`TransferCodeError::MalformedCode`] or [`TransferCodeError::MissingSourceUrl`].
pub fn parse_join_spec(
    raw: &str,
    fallback_url: Option<&str>,
) -> Result<(String, String), TransferCodeError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(TransferCodeError::MalformedCode);
    }
    let (url, code) = if let Some((left, right)) = trimmed.split_once('#') {
        let _ = parse_transfer_code(right)?;
        let clean_url = left.trim().trim_end_matches('/');
        if clean_url.is_empty() {
            let fallback = fallback_url
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or(TransferCodeError::MissingSourceUrl)?;
            (
                fallback.trim_end_matches('/').to_owned(),
                right.trim().to_owned(),
            )
        } else {
            (clean_url.to_owned(), right.trim().to_owned())
        }
    } else {
        let _ = parse_transfer_code(trimmed)?;
        let fallback = fallback_url
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or(TransferCodeError::MissingSourceUrl)?;
        (
            fallback.trim_end_matches('/').to_owned(),
            trimmed.to_owned(),
        )
    };
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(TransferCodeError::MissingSourceUrl);
    }
    Ok((url, code))
}

/// Encodes a 32-byte key or token as unpadded URL-safe base64.
#[must_use]
pub fn encode_token_b64(token: &[u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(token)
}

/// Decodes an unpadded URL-safe base64 32-byte key or token.
///
/// # Errors
///
/// [`TransferCodeError::MalformedToken`] when decoding fails or length is not 32 bytes.
pub fn decode_token_b64(encoded: &str) -> Result<Zeroizing<[u8; 32]>, TransferCodeError> {
    let decoded = Zeroizing::new(
        URL_SAFE_NO_PAD
            .decode(encoded.trim())
            .map_err(|_| TransferCodeError::MalformedToken)?,
    );
    if decoded.len() != 32 {
        return Err(TransferCodeError::MalformedToken);
    }
    let mut out = Zeroizing::new([0_u8; 32]);
    out.copy_from_slice(&decoded);
    Ok(out)
}

/// Computes the domain-separated SHA-256 hash stored for a 32-byte token.
#[must_use]
pub fn hash_token(token: &[u8; 32]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(HASH_DOMAIN);
    hasher.update(token);
    hasher.finalize().into()
}

/// Computes the 16-hex-char confirmation fingerprint of a 256-bit transfer key.
#[must_use]
pub fn key_fingerprint(transfer_key: &[u8; 32]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(FINGERPRINT_DOMAIN);
    hasher.update(transfer_key);
    let digest: [u8; 32] = hasher.finalize().into();
    hex_lower(&digest[..8])
}

/// Computes the deterministic SHA-256 digest over a list of `(path, size, sha256_hex)`
/// workspace manifest entries (sorted lexicographically by `path`).
#[must_use]
pub fn manifest_digest(entries: &[(&str, u64, &str)]) -> String {
    let mut sorted: Vec<(&str, u64, &str)> = entries.to_vec();
    sorted.sort_unstable_by(|a, b| a.0.cmp(b.0));
    let mut hasher = Sha256::new();
    hasher.update(MANIFEST_DOMAIN);
    for (path, size, sha) in sorted {
        hasher.update(path.as_bytes());
        hasher.update([0]);
        hasher.update(size.to_be_bytes());
        hasher.update([0]);
        hasher.update(sha.as_bytes());
        hasher.update(b"\n");
    }
    let digest: [u8; 32] = hasher.finalize().into();
    hex_lower(&digest)
}

/// Formats bytes as lowercase hex.
#[must_use]
pub fn hex_lower(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

fn derive_from_master(master: &[u8; 32]) -> DerivedTransferMaterial {
    let transfer_key = Zeroizing::new(domain_sha256(KEY_DOMAIN, master));
    let redeem_token = Zeroizing::new(domain_sha256(REDEEM_DOMAIN, master));
    let handover_token = Zeroizing::new(domain_sha256(HANDOVER_DOMAIN, master));
    let demote_token = Zeroizing::new(domain_sha256(DEMOTE_DOMAIN, master));
    let fingerprint = key_fingerprint(&transfer_key);
    DerivedTransferMaterial {
        transfer_key,
        redeem_token,
        handover_token,
        demote_token,
        fingerprint,
    }
}

fn domain_sha256(domain: &[u8], secret: &[u8; 32]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(domain);
    hasher.update(secret);
    hasher.finalize().into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::random::OsRandom;

    fn t(secs: i64) -> Timestamp {
        Timestamp::from_second(secs).unwrap()
    }

    #[test]
    fn domain_separation_yields_distinct_secrets_and_redacted_debug() {
        let mut reg = TicketRegistry::new();
        let now = t(1_800_000_000);
        let minted = reg.mint(&OsRandom, now, DEFAULT_TTL_SECS, true).unwrap();
        assert!(minted.code.starts_with(TRANSFER_CODE_PREFIX));
        assert!(!format!("{minted:?}").contains(minted.code.as_str()));
        assert!(!format!("{reg:?}").contains("redeem"));

        let derived = parse_transfer_code(&minted.code).unwrap();
        assert_ne!(
            derived.transfer_key.as_slice(),
            derived.redeem_token.as_slice()
        );
        assert_ne!(
            derived.redeem_token.as_slice(),
            derived.handover_token.as_slice()
        );
        assert_ne!(
            derived.handover_token.as_slice(),
            derived.demote_token.as_slice()
        );
        assert_eq!(derived.fingerprint, minted.fingerprint);
        assert_eq!(derived.fingerprint.len(), 16);
        assert!(format!("{derived:?}").contains(&derived.fingerprint));
        assert!(!format!("{derived:?}").contains(&encode_token_b64(&derived.transfer_key)));
        assert_eq!(
            decode_token_b64(&encode_token_b64(&derived.transfer_key)).unwrap(),
            derived.transfer_key
        );
    }

    #[test]
    fn single_use_export_handover_demote_and_ttl_enforcement() {
        let mut reg = TicketRegistry::new();
        let now = t(1_800_000_000);
        let minted = reg.mint(&OsRandom, now, 120, false).unwrap();
        let derived = parse_transfer_code(&minted.code).unwrap();

        // Wrong token fails.
        assert_eq!(
            reg.redeem_export(&[0xAA; 32], now).unwrap_err(),
            TicketError::Invalid
        );

        // First export redemption succeeds and moves key out.
        let redeemed = reg.redeem_export(&derived.redeem_token, now).unwrap();
        assert_eq!(redeemed.transfer_key, derived.transfer_key);
        assert!(!redeemed.include_machine_key);
        assert_eq!(redeemed.fingerprint, minted.fingerprint);

        // Replay is rejected with AlreadyUsed.
        assert_eq!(
            reg.redeem_export(&derived.redeem_token, now).unwrap_err(),
            TicketError::AlreadyUsed
        );

        // Handover & demote tokens each work once until expiry.
        reg.redeem_handover(&derived.handover_token, now).unwrap();
        assert_eq!(
            reg.redeem_handover(&derived.handover_token, now)
                .unwrap_err(),
            TicketError::AlreadyUsed
        );
        reg.redeem_demote(&derived.demote_token, now).unwrap();
        assert_eq!(
            reg.redeem_demote(&derived.demote_token, now).unwrap_err(),
            TicketError::AlreadyUsed
        );

        // Expired ticket fails with Expired even before prune runs.
        let second = reg.mint(&OsRandom, now, 60, false).unwrap();
        let second_derived = parse_transfer_code(&second.code).unwrap();
        let past = now + SignedDuration::from_secs(61);
        assert_eq!(
            reg.redeem_export(&second_derived.redeem_token, past)
                .unwrap_err(),
            TicketError::Expired
        );
        assert_eq!(
            reg.redeem_handover(&second_derived.handover_token, past)
                .unwrap_err(),
            TicketError::Expired
        );
        assert_eq!(
            reg.redeem_demote(&second_derived.demote_token, past)
                .unwrap_err(),
            TicketError::Expired
        );
        reg.prune_expired(past);
        assert_eq!(reg.len(), 1);
    }

    #[test]
    fn join_spec_and_manifest_digest_rules() {
        let mut reg = TicketRegistry::new();
        let minted = reg
            .mint(&OsRandom, t(1_800_000_000), DEFAULT_TTL_SECS, false)
            .unwrap();
        let code = minted.code.as_str();

        assert_eq!(
            parse_join_spec(code, Some("https://source.example.com/")).unwrap(),
            ("https://source.example.com".to_owned(), code.to_owned())
        );
        assert_eq!(
            parse_join_spec(&format!("https://source.example.com#{code}"), None).unwrap(),
            ("https://source.example.com".to_owned(), code.to_owned())
        );
        assert_eq!(
            parse_join_spec(code, None).unwrap_err(),
            TransferCodeError::MissingSourceUrl
        );
        assert_eq!(
            parse_transfer_code("not_a_code").unwrap_err(),
            TransferCodeError::MalformedCode
        );

        let d1 = manifest_digest(&[("b.txt", 2, "aa"), ("a.txt", 1, "bb")]);
        let d2 = manifest_digest(&[("a.txt", 1, "bb"), ("b.txt", 2, "aa")]);
        assert_eq!(d1, d2);
        assert_ne!(
            d1,
            manifest_digest(&[("a.txt", 1, "cc"), ("b.txt", 2, "aa")])
        );
    }
}
