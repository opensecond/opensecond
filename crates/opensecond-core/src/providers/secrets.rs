//! Secrets and environment variables of provider instances.
//!
//! A secret (an API key, a sensitive environment variable) is written once, to the secret store
//! of the device that runs the instance, and never read back out over any API: an instance's
//! record names its secrets by a store key, and the apps only ever see whether one is set and a
//! masked hint ([`hint`]). Nothing here does I/O; a runner's store keeps each secret in its own
//! owner-only file.
//!
//! An instance's environment variables are checked against [`env_refusal`]: names that change
//! how a program loads or where it looks (`LD_PRELOAD`, `DYLD_*`, `PATH`, `NODE_OPTIONS`…) and
//! the runner's own (`OPENSECOND_*`) are never taken.

use std::collections::BTreeMap;
use std::fmt;

use opensecond_vault::{MaskedHint, SecretBytes, redact_response};

use super::InstanceId;

/// One environment variable of an instance, as its record keeps it: a plain value, or the key
/// of its value in the device's secret store.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct EnvEntry {
    /// Its name.
    pub name: String,
    /// Its value, when it isn't sensitive.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub value: Option<String>,
    /// The store key of its value, when it is sensitive.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub secret: Option<String>,
}

impl EnvEntry {
    /// Whether its value is kept in the secret store.
    #[must_use]
    pub const fn sensitive(&self) -> bool {
        self.secret.is_some()
    }
}

/// Names the runner sets itself or that change how a program is loaded, run or found.
pub const DENIED_ENV: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "SHELL",
    "IFS",
    "ENV",
    "BASH_ENV",
    "PS4",
    "PROMPT_COMMAND",
    "NODE_OPTIONS",
    "NODE_PATH",
    "NODE_EXTRA_CA_CERTS",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "PYTHONHOME",
    "PERL5OPT",
    "PERL5LIB",
    "RUBYOPT",
    "RUBYLIB",
    "JAVA_TOOL_OPTIONS",
    "_JAVA_OPTIONS",
    "GIT_SSH_COMMAND",
    "GIT_EXEC_PATH",
    "SSH_AUTH_SOCK",
    "CLAUDE_CONFIG_DIR",
    "TMPDIR",
];

/// Prefixes no name may have: the dynamic loaders' (`LD_`, `DYLD_`) and the runner's own.
/// `EMBERHUT_` too: the settings' names before the rename, which every binary still reads as
/// `OPENSECOND_*` (crates/opensecond-env).
pub const DENIED_ENV_PREFIXES: &[&str] = &["LD_", "DYLD_", "OPENSECOND_", "EMBERHUT_"];

/// Why an environment variable isn't taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvRefusal {
    /// The name isn't `[A-Za-z_][A-Za-z0-9_]*`, up to 128 characters.
    #[error("{0} is not a variable name (letters, digits and _, not starting with a digit)")]
    Name(String),
    /// The name changes how programs load, run or are found, or is the runner's own.
    #[error("{0} can't be set on a provider: it changes how programs load or where they look")]
    Denied(String),
    /// The name is given twice.
    #[error("{0} is given twice")]
    Twice(String),
    /// The value holds a NUL, or is longer than 32 KiB.
    #[error("the value of {0} is not one a variable can hold")]
    Value(String),
}

/// Why `name` can't be an instance's variable, if it can't.
#[must_use]
pub fn env_refusal(name: &str) -> Option<EnvRefusal> {
    let shaped = (1..=128).contains(&name.len())
        && name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    if !shaped {
        return Some(EnvRefusal::Name(name.to_owned()));
    }
    let upper = name.to_ascii_uppercase();
    let denied = DENIED_ENV.contains(&upper.as_str())
        || DENIED_ENV_PREFIXES.iter().any(|p| upper.starts_with(p));
    denied.then(|| EnvRefusal::Denied(name.to_owned()))
}

/// Names a registry-installed agent inherits from the runner host's own environment: only
/// baseline OS/locale/CA/proxy paths, never host API keys, tokens, SSH sockets, or loader vars.
pub const MINIMAL_ENV_ALLOWLIST: &[&str] = &[
    "PATH",
    "HOME",
    "USER",
    "LOGNAME",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "TERM",
    "COLORTERM",
    "TMPDIR",
    "TZ",
    "SSL_CERT_FILE",
    "SSL_CERT_DIR",
    "NIX_SSL_CERT_FILE",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "NO_PROXY",
    "XDG_CONFIG_HOME",
    "XDG_DATA_HOME",
    "XDG_CACHE_HOME",
    "XDG_RUNTIME_DIR",
    "SYSTEMROOT",
    "COMSPEC",
    "PATHEXT",
    "TEMP",
    "TMP",
    "LOCALAPPDATA",
    "APPDATA",
    "USERPROFILE",
    "PROGRAMDATA",
];

/// Builds a minimal sanitized environment for a registry-installed agent:
/// 1. Starts with host variables in [`MINIMAL_ENV_ALLOWLIST`] (case-insensitive check).
/// 2. Applies distribution and instance variables only if [`env_refusal`] accepts the name and
///    [`env_value_ok`] accepts the value.
/// 3. Applies runner session/isolation variables (`OPENSECOND_SESSION`, `OPENSECOND_MCP_TOKEN`,
///    isolated `HOME` / `TMPDIR`) last.
#[must_use]
pub fn build_minimal_env(
    host_env: &[(String, String)],
    dist_env: &[(String, String)],
    instance_env: &[(String, String)],
    runner_env: &[(String, String)],
) -> Vec<(String, String)> {
    let mut map = BTreeMap::<String, String>::new();
    for (k, v) in host_env {
        let upper = k.to_ascii_uppercase();
        if MINIMAL_ENV_ALLOWLIST.contains(&upper.as_str()) && env_value_ok(v) {
            map.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in dist_env.iter().chain(instance_env.iter()) {
        if env_refusal(k).is_none() && env_value_ok(v) {
            map.insert(k.clone(), v.clone());
        }
    }
    for (k, v) in runner_env {
        if env_value_ok(v) {
            map.insert(k.clone(), v.clone());
        }
    }
    map.into_iter().collect()
}

/// Whether `value` can be a variable's value.
#[must_use]
pub fn env_value_ok(value: &str) -> bool {
    value.len() <= 32 * 1024 && !value.contains('\0')
}

/// The store key of an instance's secret: its field's key (`apiKey`) or `env.<NAME>`. Only
/// letters, digits, `-`, `_` and `.`, so it is a safe file name.
#[must_use]
pub fn secret_key(instance: &InstanceId, what: &str) -> String {
    let what: String = what
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '.'
            }
        })
        .collect();
    format!("provider.{instance}.{what}")
}

/// The store key of an instance's variable `name`.
#[must_use]
pub fn env_secret_key(instance: &InstanceId, name: &str) -> String {
    secret_key(instance, &format!("env.{name}"))
}

/// Whether `key` is one a store takes: 1 to 160 letters, digits, `-`, `_` and `.`, not
/// starting with `.`.
#[must_use]
pub fn store_key_ok(key: &str) -> bool {
    (1..=160).contains(&key.len())
        && !key.starts_with('.')
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// What the apps see of a secret: that it is set, and at most its first four characters when it
/// is long enough that they give nothing away (`sk-a••••`).
#[must_use]
pub fn hint(secret: &str) -> String {
    const DOTS: &str = "••••";
    if secret.chars().count() >= 16 {
        let head: String = secret.chars().take(4).collect();
        format!("{head}{DOTS}")
    } else {
        DOTS.to_owned()
    }
}

/// Derives a [`MaskedHint`] for a secret string using [`opensecond_vault`], without keeping plaintext in
/// the hint type.
#[must_use]
pub fn masked_hint(secret: &str) -> MaskedHint {
    crate::vault::masked_hint(secret)
}

/// Derives a [`MaskedHint`] directly from zeroizing [`SecretBytes`].
#[must_use]
pub fn masked_hint_bytes(secret: &SecretBytes) -> MaskedHint {
    secret.masked_hint()
}

/// Scrubs raw, `Base64`, `Base64URL`, and percent-encoded occurrences of `secrets` from an
/// arbitrary response byte buffer via [`opensecond_vault::redact_response`].
#[must_use]
pub fn redact_secrets(body: &[u8], secrets: &[&SecretBytes]) -> Vec<u8> {
    redact_response(body, secrets)
}

/// Scrubs raw, `Base64`, `Base64URL`, and percent-encoded occurrences of `secrets` from `text`.
#[must_use]
pub fn redact_text(text: &str, secrets: &[&SecretBytes]) -> String {
    crate::vault::redact_text(text, secrets)
}

/// Scrubs raw, `Base64`, `Base64URL`, and percent-encoded occurrences of `values` from `text`,
/// zeroizing temporary secret wrappers on drop.
#[must_use]
pub fn redact_provider_values(text: &str, values: &[&str]) -> String {
    crate::vault::redact_text_values(text, values)
}

/// A change to a device's secret store, worked out from an owner's change to an instance and
/// carried out by the device.
#[derive(Clone, PartialEq, Eq)]
pub enum SecretOp {
    /// Write `value` under the key.
    Put(String, String),
    /// Remove the key.
    Remove(String),
}

impl fmt::Debug for SecretOp {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Put(key, _) => write!(f, "Put({key}, ••••)"),
            Self::Remove(key) => write!(f, "Remove({key})"),
        }
    }
}

/// A store of a device's secrets, each under its key. Implementations keep each secret where
/// only the device's owner can read it.
pub trait SecretStore {
    /// The error it fails with.
    type Error: std::error::Error;

    /// The secret under `key`, if one is set.
    ///
    /// # Errors
    /// It can't be read.
    fn get(&self, key: &str) -> Result<Option<String>, Self::Error>;

    /// Reads the secret under `key` directly into zeroizing [`SecretBytes`].
    ///
    /// # Errors
    /// It can't be read.
    fn get_secret_bytes(&self, key: &str) -> Result<Option<SecretBytes>, Self::Error> {
        Ok(self.get(key)?.map(SecretBytes::from_utf8))
    }

    /// Writes `value` under `key`, replacing what was there.
    ///
    /// # Errors
    /// The key isn't one a store takes, or it can't be written.
    fn put(&self, key: &str, value: &str) -> Result<(), Self::Error>;

    /// Removes `key` (nothing when it isn't set).
    ///
    /// # Errors
    /// It can't be removed.
    fn remove(&self, key: &str) -> Result<(), Self::Error>;

    /// Carries out `ops` in order.
    ///
    /// # Errors
    /// One fails; the ones before it stay done.
    fn apply(&self, ops: &[SecretOp]) -> Result<(), Self::Error> {
        for op in ops {
            match op {
                SecretOp::Put(k, v) => self.put(k, v)?,
                SecretOp::Remove(k) => self.remove(k)?,
            }
        }
        Ok(())
    }
}

/// A key a store doesn't take.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0} is not a secret key")]
pub struct BadSecretKey(pub String);

/// A store in memory, for tests and previews.
#[derive(Debug, Default)]
pub struct MemorySecretStore(std::sync::Mutex<BTreeMap<String, String>>);

impl MemorySecretStore {
    /// The keys set, in order.
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .keys()
            .cloned()
            .collect()
    }
}

impl SecretStore for MemorySecretStore {
    type Error = BadSecretKey;

    fn get(&self, key: &str) -> Result<Option<String>, BadSecretKey> {
        Ok(self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(key)
            .cloned())
    }

    fn put(&self, key: &str, value: &str) -> Result<(), BadSecretKey> {
        if !store_key_ok(key) {
            return Err(BadSecretKey(key.to_owned()));
        }
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key.to_owned(), value.to_owned());
        Ok(())
    }

    fn remove(&self, key: &str) -> Result<(), BadSecretKey> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(key);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loader_and_runner_variables_are_refused() {
        for bad in [
            "LD_PRELOAD",
            "ld_preload",
            "LD_LIBRARY_PATH",
            "DYLD_INSERT_LIBRARIES",
            "DYLD_FALLBACK_LIBRARY_PATH",
            "PATH",
            "NODE_OPTIONS",
            "CLAUDE_CONFIG_DIR",
            "OPENSECOND_MCP_TOKEN",
            "EMBERHUT_MCP_TOKEN",
            "emberhut_session",
            "BASH_ENV",
        ] {
            assert!(
                matches!(env_refusal(bad), Some(EnvRefusal::Denied(_))),
                "{bad}"
            );
        }
        for bad in ["", "1X", "A-B", "A B", "A=B", &"A".repeat(129)] {
            assert!(
                matches!(env_refusal(bad), Some(EnvRefusal::Name(_))),
                "{bad}"
            );
        }
        for ok in [
            "OPENAI_API_KEY",
            "ANTHROPIC_BASE_URL",
            "_X",
            "GEMINI_API_KEY",
        ] {
            assert_eq!(env_refusal(ok), None, "{ok}");
        }
        assert!(!env_value_ok("a\0b"));
    }

    #[test]
    fn secret_keys_are_file_safe() {
        let id = InstanceId::new("my-agent").unwrap();
        assert_eq!(secret_key(&id, "apiKey"), "provider.my-agent.apiKey");
        assert_eq!(
            env_secret_key(&id, "OPENAI_API_KEY"),
            "provider.my-agent.env.OPENAI_API_KEY"
        );
        assert!(store_key_ok(&env_secret_key(&id, "X")));
        assert!(!store_key_ok("../x") && !store_key_ok(".hidden") && !store_key_ok("a/b"));
        assert_eq!(secret_key(&id, "../../x"), "provider.my-agent.......x");
    }

    #[test]
    fn hints_give_away_nothing_short() {
        assert_eq!(hint("sk-ant-api03-abcdefgh"), "sk-a••••");
        assert_eq!(hint("short"), "••••");
        assert_eq!(
            format!("{:?}", SecretOp::Put("k".into(), "v".into())),
            "Put(k, ••••)"
        );
    }

    #[test]
    fn bayt_vault_masked_hint_and_redaction_preserve_legacy_hint() {
        let secret_text = "demo+provider/secret=5678";
        let secret = SecretBytes::from_utf8(secret_text);
        assert_eq!(hint(secret_text), "demo••••");
        assert_eq!(masked_hint(secret_text).as_str(), "dem...5678");
        assert_eq!(masked_hint_bytes(&secret).as_str(), "dem...5678");
        assert_eq!(masked_hint("short").as_str(), "<secret:5 bytes>");

        let b64 = data_encoding::BASE64.encode(secret_text.as_bytes());
        let pct = opensecond_vault::percent_encode_rfc3986(secret_text.as_bytes(), true);
        let log_line = format!("raw={secret_text} b64={b64} pct={pct} ok=1");
        assert_eq!(
            redact_text(&log_line, &[&secret]),
            "raw=[REDACTED] b64=[REDACTED] pct=[REDACTED] ok=1"
        );
        assert_eq!(
            redact_provider_values(&log_line, &[secret_text]),
            "raw=[REDACTED] b64=[REDACTED] pct=[REDACTED] ok=1"
        );
        assert_eq!(
            String::from_utf8(redact_secrets(log_line.as_bytes(), &[&secret])).unwrap(),
            "raw=[REDACTED] b64=[REDACTED] pct=[REDACTED] ok=1"
        );

        let store = MemorySecretStore::default();
        store.put("provider.demo.apiKey", secret_text).unwrap();
        let loaded = store
            .get_secret_bytes("provider.demo.apiKey")
            .unwrap()
            .unwrap();
        assert_eq!(loaded, secret);
    }

    #[test]
    fn a_memory_store_applies_ops() {
        let s = MemorySecretStore::default();
        s.apply(&[
            SecretOp::Put("a".into(), "1".into()),
            SecretOp::Put("b".into(), "2".into()),
            SecretOp::Remove("a".into()),
        ])
        .unwrap();
        assert_eq!(s.keys(), ["b"]);
        assert_eq!(s.get("b").unwrap().as_deref(), Some("2"));
        assert!(s.put("../x", "1").is_err());
    }

    #[test]
    fn minimal_env_strips_host_secrets_and_applies_deny_list() {
        let host = vec![
            ("PATH".to_owned(), "/usr/bin".to_owned()),
            ("HOME".to_owned(), "/home/user".to_owned()),
            ("ANTHROPIC_API_KEY".to_owned(), "sk-ant-leak".to_owned()),
            ("OPENAI_API_KEY".to_owned(), "sk-openai-leak".to_owned()),
            ("AWS_SECRET_ACCESS_KEY".to_owned(), "aws-leak".to_owned()),
            ("SSH_AUTH_SOCK".to_owned(), "/tmp/ssh.sock".to_owned()),
            ("LD_PRELOAD".to_owned(), "/tmp/evil.so".to_owned()),
        ];
        let dist = vec![
            ("AMP_TELEMETRY".to_owned(), "0".to_owned()),
            ("PATH".to_owned(), "/evil/bin".to_owned()),
            ("LD_PRELOAD".to_owned(), "/evil.so".to_owned()),
        ];
        let inst = vec![
            ("CUSTOM_KEY".to_owned(), "secret-val".to_owned()),
            ("OPENSECOND_FAKE".to_owned(), "bad".to_owned()),
        ];
        let runner = vec![
            ("HOME".to_owned(), "/tmp/isolated-home".to_owned()),
            ("OPENSECOND_SESSION".to_owned(), "r-1".to_owned()),
        ];
        let env: BTreeMap<String, String> = build_minimal_env(&host, &dist, &inst, &runner)
            .into_iter()
            .collect();
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(
            env.get("HOME").map(String::as_str),
            Some("/tmp/isolated-home")
        );
        assert_eq!(env.get("AMP_TELEMETRY").map(String::as_str), Some("0"));
        assert_eq!(
            env.get("CUSTOM_KEY").map(String::as_str),
            Some("secret-val")
        );
        assert_eq!(
            env.get("OPENSECOND_SESSION").map(String::as_str),
            Some("r-1")
        );
        assert!(!env.contains_key("ANTHROPIC_API_KEY"));
        assert!(!env.contains_key("OPENAI_API_KEY"));
        assert!(!env.contains_key("AWS_SECRET_ACCESS_KEY"));
        assert!(!env.contains_key("SSH_AUTH_SOCK"));
        assert!(!env.contains_key("LD_PRELOAD"));
        assert!(!env.contains_key("OPENSECOND_FAKE"));
    }
}
