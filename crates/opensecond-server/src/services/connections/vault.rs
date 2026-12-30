//! Every connection secret, sealed by `opensecond-vault` (ADR 0046 Section 2): the one key
//! hierarchy for OAuth tokens, MCP client registrations and API keys.
//!
//! [`ConnectionVault`] is a thin adapter that implements the connector libraries' three secret
//! ports over the vault, so `opensecond-connector-oauth`'s own envelope cipher is never used:
//!
//! - [`SecretStore`] (`opensecond-connector-core`): one sealed value per connection and key.
//! - [`SecretCipher`] (`opensecond-connector-oauth`): the access and refresh tokens inside an
//!   OAuth record, each sealed with a fresh data key wrapped by the host key, bound to the
//!   tenant (the AAD).
//! - [`OAuthTokenStore`] (`opensecond-connector-oauth`): the OAuth record itself, sealed again
//!   as a whole, with the single-host refresh lock held in memory.
//!
//! The host key-encryption key lives in the secrets directory (`connections-vault-key`, mode
//! `0600`), made on first use. Sealed values live in `connection_secrets`; nothing there can be
//! read without that key.

use std::collections::BTreeMap;
use std::fmt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};

use super::host::ConnectionStorage;
use opensecond_connector_core::{BoxFuture, SecretError, SecretStore, TenantKey};
use opensecond_connector_oauth::{
    OAuthError, OAuthTokenStore, RefreshLock, SealedEnvelope, SecretCipher, StoredOAuthRecord,
};
use opensecond_core::Clock;
use opensecond_core::RandomSource;
use opensecond_core::vault::{
    ContentDigest, KeyEncryptionKey, KeyEpoch, NONCE_LEN, SealedSecret, SecretBytes, SecretMeta,
    SecretName, VaultId, Version, seal_with_random, unseal_secret,
};
use tokio::sync::OnceCell;
use zeroize::Zeroizing;

use opensecond_plugin_sdk::secrets::Secrets;

/// The file in the secrets directory that holds the host key-encryption key (hex).
pub const KEY_FILE: &str = "connections-vault-key";
/// The vault's id for connection secrets.
const VAULT_ID: &str = "opensecond-connections";
/// The key under which a connection's OAuth record is kept.
pub const OAUTH_RECORD: &str = "oauth-record";
/// The key id an envelope sealed here carries.
const KEY_ID: &str = "opensecond-vault:1";

/// Why a secret couldn't be sealed, opened, read or written.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum VaultError {
    /// The host key couldn't be read or made.
    #[error("the connections key couldn't be read or made: {0}")]
    Key(String),
    /// Sealing or opening failed (a tampered or foreign value).
    #[error("a connection secret couldn't be sealed or opened: {0}")]
    Crypto(String),
    /// The database failed.
    #[error("a connection secret couldn't be read or written: {0}")]
    Store(String),
}

/// The vault-backed secret store, cipher and OAuth token store of every connection.
#[derive(Clone)]
pub struct ConnectionVault {
    inner: Arc<Inner>,
}

struct Inner {
    store: Arc<dyn ConnectionStorage>,
    secrets: Secrets,
    random: Arc<dyn RandomSource>,
    clock: Arc<dyn Clock>,
    kek: OnceCell<KeyEncryptionKey>,
    locks: Mutex<BTreeMap<TenantKey, RefreshLock>>,
    fencing: std::sync::atomic::AtomicU64,
}

impl fmt::Debug for ConnectionVault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ConnectionVault").finish_non_exhaustive()
    }
}

impl ConnectionVault {
    /// The vault over `store`, its key in `secrets_dir`.
    #[must_use]
    pub fn new(
        store: Arc<dyn ConnectionStorage>,
        secrets_dir: PathBuf,
        random: Arc<dyn RandomSource>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                store,
                secrets: Secrets::new(secrets_dir),
                random,
                clock,
                kek: OnceCell::new(),
                locks: Mutex::new(BTreeMap::new()),
                fencing: std::sync::atomic::AtomicU64::new(0),
            }),
        }
    }

    /// The store the sealed values are kept in.
    #[must_use]
    pub fn store(&self) -> &Arc<dyn ConnectionStorage> {
        &self.inner.store
    }

    async fn kek(&self) -> Result<&KeyEncryptionKey, VaultError> {
        self.inner
            .kek
            .get_or_try_init(|| async {
                let kept = self.inner.secrets.read(KEY_FILE).await;
                let bytes = if kept.is_empty() {
                    let mut fresh = Zeroizing::new([0_u8; 32]);
                    self.inner
                        .random
                        .fill(fresh.as_mut_slice())
                        .map_err(|e| VaultError::Key(e.to_string()))?;
                    self.inner
                        .secrets
                        .write(KEY_FILE, &hex(fresh.as_slice()))
                        .await
                        .map_err(|e| VaultError::Key(e.to_string()))?;
                    fresh
                } else {
                    let decoded = Zeroizing::new(
                        unhex(&kept).ok_or_else(|| VaultError::Key("not hex".to_owned()))?,
                    );
                    let mut key = Zeroizing::new([0_u8; 32]);
                    if decoded.len() != key.len() {
                        return Err(VaultError::Key("not a 256-bit key".to_owned()));
                    }
                    key.copy_from_slice(&decoded);
                    key
                };
                Ok(KeyEncryptionKey::from_bytes(*bytes))
            })
            .await
    }

    /// Seals `plaintext` under the name `name` (made from `context`).
    async fn seal_value(
        &self,
        context: &str,
        plaintext: &[u8],
    ) -> Result<SealedSecret, VaultError> {
        let kek = self.kek().await?;
        let meta = meta(context)?;
        seal_with_random(
            kek,
            meta,
            &SecretBytes::from_slice(plaintext),
            self.inner.random.as_ref(),
        )
        .map_err(|e| VaultError::Crypto(e.to_string()))
    }

    async fn open_value(
        &self,
        context: &str,
        sealed: &SealedSecret,
    ) -> Result<SecretBytes, VaultError> {
        let kek = self.kek().await?;
        unseal_secret(kek, sealed, &meta(context)?).map_err(|e| VaultError::Crypto(e.to_string()))
    }

    /// Seals and keeps `value` as `connection`'s secret `key`.
    ///
    /// # Errors
    ///
    /// [`VaultError`].
    pub async fn put(&self, connection: &str, key: &str, value: &str) -> Result<(), VaultError> {
        let sealed = self
            .seal_value(&context(connection, key), value.as_bytes())
            .await?;
        let text = serde_json::to_string(&sealed).map_err(|e| VaultError::Crypto(e.to_string()))?;
        self.inner
            .store
            .connector_put_secret(connection, key, &text, self.inner.clock.now())
            .await
            .map_err(|e| VaultError::Store(e.to_string()))
    }

    /// `connection`'s secret `key`, opened; none when there is none.
    ///
    /// # Errors
    ///
    /// [`VaultError`] (a sealed value that doesn't open is an error, never empty).
    pub async fn get(&self, connection: &str, key: &str) -> Result<Option<String>, VaultError> {
        let Some(text) = self
            .inner
            .store
            .connector_secret(connection, key)
            .await
            .map_err(|e| VaultError::Store(e.to_string()))?
        else {
            return Ok(None);
        };
        let sealed: SealedSecret =
            serde_json::from_str(&text).map_err(|e| VaultError::Crypto(e.to_string()))?;
        let opened = self.open_value(&context(connection, key), &sealed).await?;
        String::from_utf8(opened.expose_secret().to_vec())
            .map(Some)
            .map_err(|_| VaultError::Crypto("not text".to_owned()))
    }

    /// Deletes `connection`'s secret `key`.
    ///
    /// # Errors
    ///
    /// [`VaultError::Store`].
    pub async fn delete(&self, connection: &str, key: &str) -> Result<(), VaultError> {
        self.inner
            .store
            .connector_delete_secret(connection, key)
            .await
            .map(drop)
            .map_err(|e| VaultError::Store(e.to_string()))
    }

    /// Deletes every secret of `connection`; how many there were.
    ///
    /// # Errors
    ///
    /// [`VaultError::Store`].
    pub async fn purge(&self, connection: &str) -> Result<usize, VaultError> {
        let names = self
            .inner
            .store
            .connector_secret_names(connection)
            .await
            .map_err(|e| VaultError::Store(e.to_string()))?;
        for name in &names {
            self.delete(connection, name).await?;
        }
        Ok(names.len())
    }
}

/// The text a secret's vault name is made from.
fn context(connection: &str, key: &str) -> String {
    format!("secret\0{connection}\0{key}")
}

/// The vault metadata a value sealed for `context` carries: its name is a digest of the
/// context, so a value moved to another connection or key doesn't open.
fn meta(context: &str) -> Result<SecretMeta, VaultError> {
    let digest = ContentDigest::of_bytes(context.as_bytes()).to_hex();
    let name = SecretName::new(format!("c-{}", &digest[..40]))
        .map_err(|e| VaultError::Crypto(e.to_string()))?;
    let vault_id = VaultId::new(VAULT_ID).map_err(|e| VaultError::Crypto(e.to_string()))?;
    Ok(SecretMeta {
        vault_id,
        name,
        version: Version::new(1),
        epoch: KeyEpoch::new(1),
    })
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let text = text.trim();
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn store_error(error: &VaultError) -> SecretError {
    SecretError::Backend(error.to_string())
}

// ── opensecond-connector-core: SecretStore ──

impl SecretStore for ConnectionVault {
    fn get_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        Box::pin(async move {
            match self.get(&tenant.connection_id, key).await {
                Ok(Some(value)) if !value.is_empty() => Ok(value),
                Ok(_) => Err(SecretError::NotFound {
                    tenant: tenant.clone(),
                    key: key.to_owned(),
                }),
                Err(error) => Err(store_error(&error)),
            }
        })
    }

    fn put_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        Box::pin(async move {
            self.put(&tenant.connection_id, key, value)
                .await
                .map_err(|e| store_error(&e))
        })
    }

    fn delete_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        Box::pin(async move {
            self.delete(&tenant.connection_id, key)
                .await
                .map_err(|e| store_error(&e))
        })
    }
}

// ── opensecond-connector-oauth: SecretCipher ──

impl SecretCipher for ConnectionVault {
    fn seal<'a>(
        &'a self,
        aad: &'a str,
        plaintext: &'a [u8],
    ) -> BoxFuture<'a, Result<SealedEnvelope, OAuthError>> {
        Box::pin(async move {
            let sealed = self
                .seal_value(&format!("token\0{aad}"), plaintext)
                .await
                .map_err(|e| OAuthError::Cipher(e.to_string()))?;
            // The vault's envelope in the library's shape: the DEK's nonce and the wrapped DEK
            // together, then the payload's nonce and its ciphertext.
            let mut wrapped = sealed.dek_nonce.to_vec();
            wrapped.extend_from_slice(&sealed.wrapped_dek);
            Ok(SealedEnvelope {
                version: 1,
                key_id: Some(KEY_ID.to_owned()),
                encrypted_data_key: Some(wrapped),
                nonce: sealed.payload_nonce.to_vec(),
                ciphertext: sealed.ciphertext,
            })
        })
    }

    fn open<'a>(
        &'a self,
        aad: &'a str,
        envelope: &'a SealedEnvelope,
    ) -> BoxFuture<'a, Result<Zeroizing<Vec<u8>>, OAuthError>> {
        Box::pin(async move {
            let cipher = |why: &str| OAuthError::Cipher(why.to_owned());
            if envelope.key_id.as_deref() != Some(KEY_ID) {
                return Err(cipher("not sealed by the connections vault"));
            }
            let wrapped = envelope
                .encrypted_data_key
                .as_deref()
                .ok_or_else(|| cipher("no wrapped data key"))?;
            if wrapped.len() <= NONCE_LEN || envelope.nonce.len() != NONCE_LEN {
                return Err(cipher("a malformed envelope"));
            }
            let (dek_nonce, wrapped_dek) = wrapped.split_at(NONCE_LEN);
            let context = format!("token\0{aad}");
            let meta = meta(&context).map_err(|e| OAuthError::Cipher(e.to_string()))?;
            let mut dek_nonce_bytes = [0_u8; NONCE_LEN];
            dek_nonce_bytes.copy_from_slice(dek_nonce);
            let mut payload_nonce = [0_u8; NONCE_LEN];
            payload_nonce.copy_from_slice(&envelope.nonce);
            let sealed = SealedSecret {
                payload_epoch: meta.epoch,
                meta,
                dek_nonce: dek_nonce_bytes,
                wrapped_dek: wrapped_dek.to_vec(),
                payload_nonce,
                ciphertext: envelope.ciphertext.clone(),
            };
            let opened = self
                .open_value(&context, &sealed)
                .await
                .map_err(|e| OAuthError::Cipher(e.to_string()))?;
            Ok(Zeroizing::new(opened.expose_secret().to_vec()))
        })
    }
}

// ── opensecond-connector-oauth: OAuthTokenStore ──

impl OAuthTokenStore for ConnectionVault {
    fn get_record<'a>(
        &'a self,
        tenant: &'a TenantKey,
    ) -> BoxFuture<'a, Result<Option<StoredOAuthRecord>, OAuthError>> {
        Box::pin(async move {
            let text = self
                .get(&tenant.connection_id, OAUTH_RECORD)
                .await
                .map_err(|e| OAuthError::Store(e.to_string()))?;
            text.map(|t| serde_json::from_str(&t).map_err(|e| OAuthError::Store(e.to_string())))
                .transpose()
        })
    }

    fn put_record<'a>(
        &'a self,
        record: &'a StoredOAuthRecord,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            let text =
                serde_json::to_string(record).map_err(|e| OAuthError::Store(e.to_string()))?;
            self.put(&record.tenant.connection_id, OAUTH_RECORD, &text)
                .await
                .map_err(|e| OAuthError::Store(e.to_string()))
        })
    }

    fn delete_record<'a>(&'a self, tenant: &'a TenantKey) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            self.delete(&tenant.connection_id, OAUTH_RECORD)
                .await
                .map_err(|e| OAuthError::Store(e.to_string()))
        })
    }

    fn mark_reauth_required<'a>(
        &'a self,
        tenant: &'a TenantKey,
        reauth_required: bool,
        updated_at_utc: opensecond_connector_core::Timestamp,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        Box::pin(async move {
            let Some(mut record) = self.get_record(tenant).await? else {
                return Ok(());
            };
            record.reauth_required = reauth_required;
            record.updated_at_utc = updated_at_utc;
            self.put_record(&record).await
        })
    }

    fn acquire_refresh_lock<'a>(
        &'a self,
        tenant: &'a TenantKey,
        owner_id: &'a str,
        now_utc: opensecond_connector_core::Timestamp,
        ttl_secs: u64,
    ) -> BoxFuture<'a, Result<Option<RefreshLock>, OAuthError>> {
        let mut locks = self
            .inner
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let held = locks
            .get(tenant)
            .is_some_and(|lock| !lock.expires_at_utc.is_expired_at(now_utc));
        let answer = if held {
            None
        } else {
            let fencing_token = self
                .inner
                .fencing
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst)
                + 1;
            let lock = RefreshLock {
                tenant: tenant.clone(),
                owner_id: owner_id.to_owned(),
                fencing_token,
                expires_at_utc: now_utc.plus_secs(i64::try_from(ttl_secs).unwrap_or(i64::MAX)),
            };
            locks.insert(tenant.clone(), lock.clone());
            Some(lock)
        };
        drop(locks);
        Box::pin(std::future::ready(Ok(answer)))
    }

    fn release_refresh_lock<'a>(
        &'a self,
        lock: &'a RefreshLock,
    ) -> BoxFuture<'a, Result<(), OAuthError>> {
        let mut locks = self
            .inner
            .locks
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if locks.get(&lock.tenant).is_some_and(|held| {
            held.owner_id == lock.owner_id && held.fencing_token == lock.fencing_token
        }) {
            locks.remove(&lock.tenant);
        }
        drop(locks);
        Box::pin(std::future::ready(Ok(())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips() {
        let bytes = [0_u8, 1, 0xab, 0xff];
        assert_eq!(hex(&bytes), "0001abff");
        assert_eq!(unhex("0001abff").unwrap(), bytes);
        assert!(unhex("abc").is_none());
        assert!(unhex("zz").is_none());
    }

    #[test]
    fn a_secret_s_vault_name_depends_on_its_connection_and_key() {
        let a = meta(&context("gmail:work", "oauth-record")).unwrap();
        let b = meta(&context("gmail:home", "oauth-record")).unwrap();
        let c = meta(&context("gmail:work", "api-key")).unwrap();
        assert_ne!(a.name, b.name);
        assert_ne!(a.name, c.name);
        assert_eq!(a, meta(&context("gmail:work", "oauth-record")).unwrap());
    }
}
