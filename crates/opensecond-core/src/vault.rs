//! Zero-I/O cryptographic secret custody, non-exportable credential brokering, response redaction,
//! and host posture auditing bridged onto [`opensecond_vault`].
//!
//! This module keeps OpenSecond's pure domain-core boundary (explicit [`RandomSource`] and
//! [`Timestamp`], zero filesystem/network I/O) and preserves backwards compatibility with existing
//! `0600` secret files while providing:
//! - Envelope encryption (`XChaCha20-Poly1305`) with canonical length-prefixed AAD binding
//!   (`vault_id`, `name`, `version`, `epoch`) and `O(1)` key-epoch rotation via [`rewrap_dek`].
//! - Two-factor `Argon2id` + 256-bit recovery-key derivation (`derive_vault_kek`) and `X25519`
//!   multi-device key wrapping (`wrap_kek_for_device`, `unwrap_kek_for_device`).
//! - Rollback-protected cloud sync verification (`verify_and_plan_sync`, `reconcile_sync`).
//! - Non-exportable outbound credential brokering (`ProxyToken`, `ProxyLease`, `SecretBinding`,
//!   `prepare_outbound`, `export_raw`, `redact_response`).
//! - OS privilege-separation posture auditing (`IsolationBoundary`, `HostPosture`,
//!   `PostureReport`, `audit_posture`).

use std::collections::BTreeSet;

use jiff::Timestamp;
pub use opensecond_vault::{
    Argon2Params, BrokerError, BrokerRequest, CloudSlot, ContentDigest, CounterKind, CryptoError,
    DEK_AAD_TAG, DataEncryptionKey, DeviceId, DeviceKeyEnvelope, DevicePublicKey, DeviceSecretKey,
    FindingCode, HostPosture, HttpMethod, ID_MAX_LEN, IdError, InjectedRequest, InjectionMode,
    IsolationBoundary, IsolationError, KEY_LEN, KeyEncryptionKey, KeyEpoch, LocalWatermarks,
    MANIFEST_DIGEST_TAG, MaskedHint, NONCE_LEN, PAYLOAD_AAD_TAG, PROXY_TOKEN_BYTES,
    PROXY_TOKEN_PREFIX, PostureFinding, PostureReport, ProxyLease, ProxyToken, REDACTED_MARKER,
    RecoverySecretKey, RiskLevel, RollbackField, SEALED_DIGEST_TAG, SealedSecret, SecretBinding,
    SecretBytes, SecretMeta, SecretName, SlotWatermark, SyncAction, SyncError, SyncPlan, TAG_LEN,
    VaultError, VaultId, VaultManifest, Version, WRAPPED_DEK_LEN, audit_posture, canonicalize_host,
    dek_aad, derive_subkey, derive_vault_kek, export_raw, payload_aad, percent_encode_rfc3986,
    prepare_outbound, reconcile_sync, redact_response, rewrap_dek, seal_secret, unseal_secret,
    unwrap_kek_for_device, verify_and_plan_sync, wrap_kek_for_device,
};

use crate::providers::InstanceId;
use crate::random::{self, RandomError, RandomSource};
use crate::secret_link;

/// Default local vault identifier for an OpenSecond host.
pub const DEFAULT_VAULT_ID: &str = "opensecond-host";

/// Why sealing a secret with [`RandomSource`] failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SealError {
    /// Randomness source failed while generating a per-secret DEK or AEAD nonce.
    #[error("could not generate secret entropy")]
    Random(#[from] RandomError),
    /// Cryptographic envelope sealing failed.
    #[error(transparent)]
    Crypto(#[from] CryptoError),
}

/// Returns the default validated [`VaultId`] (`"opensecond-host"`).
///
/// # Errors
///
/// Returns [`IdError`] if [`DEFAULT_VAULT_ID`] fails validation.
pub fn default_vault_id() -> Result<VaultId, IdError> {
    VaultId::new(DEFAULT_VAULT_ID)
}

/// Converts a `jiff::Timestamp` to non-negative Unix seconds (`0` for pre-epoch timestamps).
#[must_use]
pub fn timestamp_secs(ts: Timestamp) -> u64 {
    u64::try_from(ts.as_second()).unwrap_or(0)
}

/// Maps an OpenSecond secret-link name onto a strict [`SecretName`].
///
/// Legacy `0600` filenames containing uppercase letters, dots, or underscores are rejected so
/// callers can fall back to compatibility paths cleanly.
///
/// # Errors
///
/// Returns [`IdError`] if `name` does not satisfy [`SecretName`] rules.
pub fn secret_name_from_link(name: &secret_link::SecretName) -> Result<SecretName, IdError> {
    SecretName::parse(name.as_str())
}

/// Deterministically maps a provider [`InstanceId`] and field/environment key onto a valid
/// lowercase kebab-case [`SecretName`] (`provider-<instance>-<field>`).
///
/// # Errors
///
/// Returns [`IdError`] if the normalized name fails [`SecretName`] validation.
pub fn secret_name_for_provider(instance: &InstanceId, field: &str) -> Result<SecretName, IdError> {
    let inst = normalize_kebab_segment(instance.as_str());
    let fld = normalize_kebab_segment(field);
    let mut combined = if fld.is_empty() {
        let hex = ContentDigest::of_bytes(field.as_bytes()).to_hex();
        format!("provider-{inst}-{}", &hex[..12])
    } else {
        format!("provider-{inst}-{fld}")
    };
    if combined.len() > ID_MAX_LEN {
        let suffix_source = format!("{}:{field}", instance.as_str());
        let hex = ContentDigest::of_bytes(suffix_source.as_bytes()).to_hex();
        let prefix_limit = ID_MAX_LEN.saturating_sub(9);
        combined.truncate(prefix_limit);
        while combined.ends_with('-') {
            combined.pop();
        }
        combined.push('-');
        combined.push_str(&hex[..8]);
    }
    SecretName::parse(&combined)
}

fn normalize_kebab_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out
}

/// Generates a fresh 256-bit [`DataEncryptionKey`] from `random`.
///
/// # Errors
///
/// Returns [`RandomError`] if `random` fails.
pub fn generate_dek(random: &dyn RandomSource) -> Result<DataEncryptionKey, RandomError> {
    Ok(DataEncryptionKey::from_bytes(random::bytes::<KEY_LEN>(
        random,
    )?))
}

/// Generates a fresh 192-bit `XChaCha20-Poly1305` nonce from `random`.
///
/// # Errors
///
/// Returns [`RandomError`] if `random` fails.
pub fn generate_nonce(random: &dyn RandomSource) -> Result<[u8; NONCE_LEN], RandomError> {
    random::bytes::<NONCE_LEN>(random)
}

/// Mints a fresh non-exportable `os_cap_<base32>` [`ProxyToken`] from `random`.
///
/// # Errors
///
/// Returns [`RandomError`] if `random` fails.
pub fn mint_proxy_token(random: &dyn RandomSource) -> Result<ProxyToken, RandomError> {
    Ok(ProxyToken::from_entropy(
        random::bytes::<PROXY_TOKEN_BYTES>(random)?,
    ))
}

/// Seals `plaintext` under `kek` with a fresh DEK and AEAD nonces sourced from `random`.
///
/// # Errors
///
/// Returns [`SealError`] if entropy generation or AEAD sealing fails.
pub fn seal_with_random(
    kek: &KeyEncryptionKey,
    meta: SecretMeta,
    plaintext: &SecretBytes,
    random: &dyn RandomSource,
) -> Result<SealedSecret, SealError> {
    let dek = generate_dek(random)?;
    let dek_nonce = generate_nonce(random)?;
    let payload_nonce = generate_nonce(random)?;
    Ok(seal_secret(
        kek,
        meta,
        plaintext,
        dek,
        dek_nonce,
        payload_nonce,
    )?)
}

/// Builds a non-exportable (`allow_export: false`) [`SecretBinding`] for outbound credential
/// brokering.
///
/// # Errors
///
/// Returns [`BrokerError`] if any host, method, or injection configuration is invalid.
pub fn non_exportable_binding(
    name: SecretName,
    allowed_hosts: impl IntoIterator<Item = String>,
    allowed_methods: BTreeSet<HttpMethod>,
    injection: InjectionMode,
) -> Result<SecretBinding, BrokerError> {
    SecretBinding::new(name, allowed_hosts, allowed_methods, injection)
}

/// Mints a time-bounded, host-scoped [`ProxyLease`] anchored at `now` for `ttl_secs`.
///
/// # Errors
///
/// Returns [`BrokerError`] if `subject`, `scope_id`, `allowed_hosts`, or `ttl_secs` is invalid.
pub fn mint_lease_at(
    token: &ProxyToken,
    secret_name: SecretName,
    subject: impl Into<String>,
    scope_id: Option<String>,
    allowed_hosts: impl IntoIterator<Item = String>,
    now: Timestamp,
    ttl_secs: u64,
) -> Result<ProxyLease, BrokerError> {
    ProxyLease::mint(
        token,
        secret_name,
        subject,
        scope_id,
        allowed_hosts,
        timestamp_secs(now),
        ttl_secs,
    )
}

/// Derives a non-secret [`MaskedHint`] from a secret string without retaining plaintext bytes.
#[must_use]
pub fn masked_hint(secret: &str) -> MaskedHint {
    SecretBytes::from_slice(secret.as_bytes()).masked_hint()
}

/// Scrubs raw, `Base64`, `Base64URL`, and percent-encoded occurrences of `secrets` from `text` via
/// [`redact_response`].
#[must_use]
pub fn redact_text(text: &str, secrets: &[&SecretBytes]) -> String {
    let scrubbed = redact_response(text.as_bytes(), secrets);
    match String::from_utf8(scrubbed) {
        Ok(clean) => clean,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    }
}

/// Scrubs raw, `Base64`, `Base64URL`, and percent-encoded occurrences of plain string `values` from
/// `text`, zeroizing temporary secret buffers on drop.
#[must_use]
pub fn redact_text_values(text: &str, values: &[&str]) -> String {
    let owned: Vec<SecretBytes> = values
        .iter()
        .filter(|value| !value.is_empty())
        .map(|value| SecretBytes::from_slice(value.as_bytes()))
        .collect();
    if owned.is_empty() {
        return text.to_owned();
    }
    let refs: Vec<&SecretBytes> = owned.iter().collect();
    redact_text(text, &refs)
}

/// Audits a host directory holding `0600` plaintext secret files shared with the caller's OS UID.
#[must_use]
pub fn audit_same_uid_secrets_dir(
    dir: impl Into<String>,
    uid: u32,
    secrets_in_env: bool,
    broker_enforced: bool,
    core_dumps_disabled: bool,
) -> PostureReport {
    audit_posture(&HostPosture {
        boundary: IsolationBoundary::SameUidPlaintextFiles { dir: dir.into() },
        vault_uid: uid,
        sibling_agent_uids: BTreeSet::from([uid]),
        secrets_in_env,
        broker_enforced,
        core_dumps_disabled,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use data_encoding::{BASE64, BASE64URL_NOPAD};

    use super::*;
    use crate::random::OsRandom;

    fn demo_kek(byte: u8) -> KeyEncryptionKey {
        KeyEncryptionKey::from_bytes([byte; KEY_LEN])
    }

    fn demo_meta(vault: &str, name: &str, version: u64, epoch: u64) -> SecretMeta {
        SecretMeta {
            vault_id: VaultId::new(vault).unwrap(),
            name: SecretName::new(name).unwrap(),
            version: Version::new(version),
            epoch: KeyEpoch::new(epoch),
        }
    }

    #[test]
    fn envelope_seal_unseal_rewrap_and_aad_slot_swap_rejection() {
        let kek_e1 = demo_kek(0x11);
        let kek_e2 = demo_kek(0x22);
        let meta_a = demo_meta("opensecond-host", "openai-api-key", 1, 1);
        let meta_b = demo_meta("opensecond-host", "anthropic-api-key", 1, 1);
        let secret = SecretBytes::from_utf8("vault-demo-api-secret-987654");

        let sealed_e1 = seal_with_random(&kek_e1, meta_a.clone(), &secret, &OsRandom).unwrap();
        let json = serde_json::to_string(&sealed_e1).unwrap();
        assert!(!json.contains("vault-demo-api-secret"));

        let opened = unseal_secret(&kek_e1, &sealed_e1, &meta_a).unwrap();
        assert_eq!(opened, secret);

        // Epoch rotation keeps payload ciphertext intact while re-wrapping the DEK.
        let sealed_e2 = rewrap_dek(
            &kek_e1,
            &kek_e2,
            KeyEpoch::new(2),
            &sealed_e1,
            generate_nonce(&OsRandom).unwrap(),
        )
        .unwrap();
        assert_eq!(sealed_e2.ciphertext, sealed_e1.ciphertext);
        assert_eq!(sealed_e2.payload_epoch, KeyEpoch::FIRST);
        assert_eq!(
            unseal_secret(&kek_e2, &sealed_e2, &sealed_e2.meta).unwrap(),
            secret
        );

        // Presenting slot A's envelope for slot B fails metadata validation.
        assert!(matches!(
            unseal_secret(&kek_e1, &sealed_e1, &meta_b),
            Err(CryptoError::MetadataMismatch)
        ));

        // Forging outer metadata onto slot A's envelope fails AEAD DEK AAD verification.
        let mut forged = sealed_e1.clone();
        forged.meta = meta_b.clone();
        assert!(matches!(
            unseal_secret(&kek_e1, &forged, &meta_b),
            Err(CryptoError::AuthenticationFailed)
        ));

        // Splicing slot A's payload ciphertext into slot B's envelope fails payload AAD verification.
        let mut spliced = seal_secret(
            &kek_e1,
            meta_b.clone(),
            &SecretBytes::from_utf8("placeholder"),
            generate_dek(&OsRandom).unwrap(),
            generate_nonce(&OsRandom).unwrap(),
            sealed_e1.payload_nonce,
        )
        .unwrap();
        spliced.ciphertext = sealed_e1.ciphertext;
        assert!(matches!(
            unseal_secret(&kek_e1, &spliced, &meta_b),
            Err(CryptoError::AuthenticationFailed)
        ));
    }

    fn make_sync_slot(
        vault_id: &VaultId,
        slot_name: &SecretName,
        version: u64,
        epoch: u64,
        secret_text: &str,
    ) -> (CloudSlot, SealedSecret) {
        let kek = demo_kek(0x33);
        let meta = SecretMeta {
            vault_id: vault_id.clone(),
            name: slot_name.clone(),
            version: Version::new(version),
            epoch: KeyEpoch::new(epoch),
        };
        let sealed =
            seal_with_random(&kek, meta, &SecretBytes::from_utf8(secret_text), &OsRandom).unwrap();
        let slot = CloudSlot {
            version: Version::new(version),
            epoch: KeyEpoch::new(epoch),
            ciphertext_digest: sealed.canonical_digest(),
            tombstoned: false,
            updated_at: 1_800_000_000 + version,
        };
        (slot, sealed)
    }

    #[test]
    fn cloud_sync_detects_manifest_slot_and_missing_slot_rollback() {
        let vault_id = default_vault_id().unwrap();
        let slot_name = SecretName::new("slack-bot-token").unwrap();
        let (slot_v2, sealed_v2) =
            make_sync_slot(&vault_id, &slot_name, 2, 2, "demo-sync-secret-value-0002");

        let manifest_v2 = VaultManifest {
            vault_id: vault_id.clone(),
            epoch: KeyEpoch::new(2),
            slots: BTreeMap::from([(slot_name.clone(), slot_v2)]),
        };
        let blobs_v2 = BTreeMap::from([(slot_name.clone(), sealed_v2.clone())]);
        let (plan, wm) = reconcile_sync(
            &LocalWatermarks::new(vault_id.clone()),
            &manifest_v2,
            &blobs_v2,
        )
        .unwrap();
        assert!(plan.has_changes());
        assert_eq!(wm.seen_manifest_epoch, KeyEpoch::new(2));

        // 1. Manifest epoch rollback.
        let mut rolled_manifest = manifest_v2.clone();
        rolled_manifest.epoch = KeyEpoch::FIRST;
        assert!(matches!(
            verify_and_plan_sync(&wm, &rolled_manifest, &blobs_v2),
            Err(SyncError::RollbackDetected {
                field: RollbackField::ManifestEpoch,
                ..
            })
        ));

        // 2. Slot version rollback.
        let (slot_v1, sealed_v1) =
            make_sync_slot(&vault_id, &slot_name, 1, 2, "demo-sync-secret-value-0001");
        let rolled_slot_manifest = VaultManifest {
            vault_id: vault_id.clone(),
            epoch: KeyEpoch::new(2),
            slots: BTreeMap::from([(slot_name.clone(), slot_v1)]),
        };
        assert!(matches!(
            verify_and_plan_sync(
                &wm,
                &rolled_slot_manifest,
                &BTreeMap::from([(slot_name.clone(), sealed_v1)])
            ),
            Err(SyncError::RollbackDetected {
                field: RollbackField::SlotVersion,
                ..
            })
        ));

        // 3. Silent disappearance of previously synced slot.
        let empty_manifest = VaultManifest {
            vault_id: vault_id.clone(),
            epoch: KeyEpoch::new(2),
            slots: BTreeMap::new(),
        };
        assert!(matches!(
            verify_and_plan_sync(&wm, &empty_manifest, &BTreeMap::new()),
            Err(SyncError::RollbackDetected {
                field: RollbackField::MissingSlot,
                ..
            })
        ));

        // 4. Equivocation: rewritten digest without advancing version/epoch.
        let mut forged_blob = sealed_v2;
        forged_blob.ciphertext[0] ^= 0xFF;
        let mut equiv_manifest = manifest_v2;
        equiv_manifest
            .slots
            .get_mut(&slot_name)
            .unwrap()
            .ciphertext_digest = forged_blob.canonical_digest();
        assert!(matches!(
            verify_and_plan_sync(
                &wm,
                &equiv_manifest,
                &BTreeMap::from([(slot_name, forged_blob)])
            ),
            Err(SyncError::EquivocationDetected { .. })
        ));
    }

    #[test]
    fn non_exportable_broker_injects_allowed_host_and_blocks_ssrf_and_export() {
        let name = SecretName::new("openai-api-key").unwrap();
        let binding = non_exportable_binding(
            name.clone(),
            ["Api.Example.com".to_owned()],
            BTreeSet::from([HttpMethod::Post]),
            InjectionMode::BearerHeader,
        )
        .unwrap();

        let secret_val = "demo-broker-credential-4321";
        let secret = SecretBytes::from_utf8(secret_val);
        assert!(matches!(
            export_raw(&binding, &secret),
            Err(BrokerError::ExportForbidden { .. })
        ));

        let token = mint_proxy_token(&OsRandom).unwrap();
        assert!(token.expose_token().starts_with(PROXY_TOKEN_PREFIX));
        let now = Timestamp::from_second(1_800_000_000).unwrap();
        let now_secs = timestamp_secs(now);
        let mut lease = mint_lease_at(
            &token,
            name,
            "coding-assistant",
            Some("session:alpha".to_owned()),
            ["api.example.com".to_owned()],
            now,
            300,
        )
        .unwrap();

        let make_req = |method: HttpMethod, host: &str, path: &str| BrokerRequest {
            token: ProxyToken::parse(token.expose_token()).unwrap(),
            method,
            target_host: host.to_owned(),
            target_path: path.to_owned(),
            headers: Vec::new(),
        };

        let mut ok_req = make_req(HttpMethod::Post, "API.EXAMPLE.COM", "/v1/responses");
        ok_req
            .headers
            .push(("Content-Type".to_owned(), "application/json".to_owned()));
        let injected = prepare_outbound(&binding, &lease, &ok_req, &secret, now_secs + 10).unwrap();
        assert_eq!(injected.target_host, "api.example.com");
        assert!(
            injected
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v == &format!("Bearer {secret_val}"))
        );
        assert!(!format!("{injected:?}").contains(secret_val));

        let ssrf_req = make_req(HttpMethod::Post, "evil.example", "/exfiltrate");
        assert!(matches!(
            prepare_outbound(&binding, &lease, &ssrf_req, &secret, now_secs + 10),
            Err(BrokerError::HostNotAllowed { .. })
        ));

        for smuggled in [
            "api.example.com:443",
            "user@api.example.com",
            "*.example.com",
        ] {
            let smuggle_req = make_req(HttpMethod::Post, smuggled, "/v1/responses");
            assert!(matches!(
                prepare_outbound(&binding, &lease, &smuggle_req, &secret, now_secs + 10),
                Err(BrokerError::InvalidHost { .. })
            ));
        }

        let bad_method_req = make_req(HttpMethod::Get, "api.example.com", "/v1/models");
        assert!(matches!(
            prepare_outbound(&binding, &lease, &bad_method_req, &secret, now_secs + 10),
            Err(BrokerError::MethodNotAllowed {
                method: HttpMethod::Get
            })
        ));
        assert!(matches!(
            prepare_outbound(&binding, &lease, &ok_req, &secret, now_secs + 300),
            Err(BrokerError::LeaseExpired { .. })
        ));
        lease.revoke();
        assert!(matches!(
            prepare_outbound(&binding, &lease, &ok_req, &secret, now_secs + 10),
            Err(BrokerError::LeaseRevoked { .. })
        ));
    }

    #[test]
    fn response_redaction_scrubs_raw_base64_base64url_and_percent_encoded_secrets() {
        let raw_text = "demo+vault/secret=9988";
        let secret = SecretBytes::from_utf8(raw_text);
        let b64 = BASE64.encode(raw_text.as_bytes());
        let b64url = BASE64URL_NOPAD.encode(raw_text.as_bytes());
        let pct_upper = percent_encode_rfc3986(raw_text.as_bytes(), true);
        let pct_lower = percent_encode_rfc3986(raw_text.as_bytes(), false);

        let payload = format!(
            "raw={raw_text}; b64={b64}; b64url={b64url}; pct={pct_upper}; pctl={pct_lower}; safe=ok"
        );
        let scrubbed_bytes = redact_response(payload.as_bytes(), &[&secret]);
        assert_eq!(
            String::from_utf8(scrubbed_bytes).unwrap(),
            "raw=[REDACTED]; b64=[REDACTED]; b64url=[REDACTED]; pct=[REDACTED]; pctl=[REDACTED]; safe=ok"
        );
        assert_eq!(
            redact_text(&payload, &[&secret]),
            "raw=[REDACTED]; b64=[REDACTED]; b64url=[REDACTED]; pct=[REDACTED]; pctl=[REDACTED]; safe=ok"
        );
        assert_eq!(
            redact_text_values(&payload, &[raw_text]),
            "raw=[REDACTED]; b64=[REDACTED]; b64url=[REDACTED]; pct=[REDACTED]; pctl=[REDACTED]; safe=ok"
        );
    }

    #[test]
    fn provider_and_link_domain_adapters_and_posture_audit() {
        let inst = InstanceId::new("My_Agent-1").unwrap();
        assert_eq!(
            secret_name_for_provider(&inst, "OPENAI_API_KEY")
                .unwrap()
                .as_str(),
            "provider-my-agent-1-openai-api-key"
        );
        assert_eq!(
            secret_name_for_provider(&inst, "apiKey").unwrap().as_str(),
            "provider-my-agent-1-apikey"
        );
        let long_field = "X".repeat(160);
        let long_name = secret_name_for_provider(&inst, &long_field).unwrap();
        assert!(long_name.as_str().len() <= ID_MAX_LEN);

        let link_name = secret_link::SecretName::parse("slack-bot-token").unwrap();
        assert_eq!(
            secret_name_from_link(&link_name).unwrap().as_str(),
            "slack-bot-token"
        );

        let hint = masked_hint("demo-vault-long-token-value-1234");
        assert_eq!(hint.as_str(), "dem...1234");

        let insecure =
            audit_same_uid_secrets_dir("/var/lib/opensecond/secrets", 1000, false, false, false);
        assert_eq!(insecure.overall_risk, RiskLevel::Critical);
        assert!(!insecure.privilege_separated);
        assert!(
            insecure
                .findings
                .iter()
                .any(|f| f.code == FindingCode::SameUidPlaintextExposure)
        );

        let isolated = audit_posture(&HostPosture {
            boundary: IsolationBoundary::LinuxSystemdCreds {
                service_user: "opensecond-vault".to_owned(),
                socket_path: "/run/opensecond/vault.sock".to_owned(),
                creds_dir: "/etc/credstore.encrypted".to_owned(),
            },
            vault_uid: 995,
            sibling_agent_uids: BTreeSet::from([1000]),
            secrets_in_env: false,
            broker_enforced: true,
            core_dumps_disabled: true,
        });
        assert_eq!(isolated.overall_risk, RiskLevel::Low);
        assert!(isolated.privilege_separated);
        assert_eq!(isolated.findings, []);
    }
}
