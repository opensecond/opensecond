//! Runtime secret resolver mapping logical `(TenantKey, key)` pairs to process environment
//! variable names or ephemeral in-memory test values without writing raw secrets to SQLite.

use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock};

use opensecond_connector_core::{BoxFuture, SecretError, SecretStore, TenantKey};

/// Validates that `name` is a safe POSIX/Windows environment variable identifier.
pub(crate) fn is_valid_env_var_name(name: &str) -> bool {
    let trimmed = name.trim();
    if trimmed.is_empty() || trimmed.len() > 128 {
        return false;
    }
    let mut chars = trimmed.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphabetic() || first == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// [`SecretStore`] resolving credentials from configured environment variables and optional
/// in-memory overrides (primarily for tests without calling `unsafe` `env::set_var`).
#[derive(Debug, Default)]
pub(crate) struct EnvOrMemorySecretStore {
    env_mappings: RwLock<BTreeMap<(TenantKey, String), String>>,
    memory_secrets: RwLock<BTreeMap<(TenantKey, String), String>>,
}

impl EnvOrMemorySecretStore {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn bind_env_var(
        &self,
        tenant: &TenantKey,
        key: impl Into<String>,
        env_var: impl Into<String>,
    ) {
        let mut guard = self
            .env_mappings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.insert((tenant.clone(), key.into()), env_var.into());
    }

    pub(crate) fn unbind_tenant(&self, tenant: &TenantKey) {
        let mut guard = self
            .env_mappings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.retain(|(t, _), _| t != tenant);
    }

    pub(crate) fn set_memory_secret(
        &self,
        tenant: &TenantKey,
        key: impl Into<String>,
        value: impl Into<String>,
    ) {
        let mut guard = self
            .memory_secrets
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.insert((tenant.clone(), key.into()), value.into());
    }

    pub(crate) fn clear_memory_secret(&self, tenant: &TenantKey, key: &str) {
        let mut guard = self
            .memory_secrets
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        guard.remove(&(tenant.clone(), key.to_owned()));
    }

    pub(crate) fn resolve_sync(
        &self,
        tenant: &TenantKey,
        key: &str,
    ) -> Result<String, SecretError> {
        let lookup = (tenant.clone(), key.to_owned());
        if let Some(value) = self
            .memory_secrets
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&lookup)
            .filter(|v| !v.is_empty())
        {
            return Ok(value.clone());
        }

        let mapped_env = self
            .env_mappings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&lookup)
            .cloned();

        if let Some(env_name) = mapped_env {
            let mapped_lookup = (tenant.clone(), env_name.clone());
            if let Some(value) = self
                .memory_secrets
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&mapped_lookup)
                .filter(|v| !v.is_empty())
            {
                return Ok(value.clone());
            }
            if let Ok(val) = std::env::var(&env_name)
                && !val.trim().is_empty()
            {
                return Ok(val);
            }
        }

        if is_valid_env_var_name(key)
            && let Ok(val) = std::env::var(key)
            && !val.trim().is_empty()
        {
            return Ok(val);
        }

        Err(SecretError::NotFound {
            tenant: tenant.clone(),
            key: key.to_owned(),
        })
    }

    pub(crate) fn is_configured(&self, tenant: &TenantKey, key: &str) -> bool {
        self.resolve_sync(tenant, key).is_ok()
    }
}

impl SecretStore for EnvOrMemorySecretStore {
    fn get_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<String, SecretError>> {
        Box::pin(std::future::ready(self.resolve_sync(tenant, key)))
    }

    fn put_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
        value: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        self.set_memory_secret(tenant, key, value);
        Box::pin(std::future::ready(Ok(())))
    }

    fn delete_secret<'a>(
        &'a self,
        tenant: &'a TenantKey,
        key: &'a str,
    ) -> BoxFuture<'a, Result<(), SecretError>> {
        self.clear_memory_secret(tenant, key);
        Box::pin(std::future::ready(Ok(())))
    }
}
