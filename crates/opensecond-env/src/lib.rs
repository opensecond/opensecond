//! Canonical `OPENSECOND_*` environment variable prefix and lookup helpers.

use std::ffi::OsString;

/// The canonical prefix for OpenSecond environment variables.
pub const PREFIX: &str = "OPENSECOND_";

/// Formats the canonical `OPENSECOND_<suffix>` environment variable name.
#[must_use]
pub fn var_name(suffix: &str) -> String {
    format!("{PREFIX}{suffix}")
}

/// Returns `true` when `name` starts with [`PREFIX`] and has a non-empty suffix.
#[must_use]
pub fn is_prefixed(name: &str) -> bool {
    name.strip_prefix(PREFIX)
        .is_some_and(|rest| !rest.is_empty())
}

/// Reads `OPENSECOND_<suffix>` from the current process environment as UTF-8.
#[must_use]
pub fn var(suffix: &str) -> Option<String> {
    std::env::var(var_name(suffix)).ok()
}

/// Reads `OPENSECOND_<suffix>` from the current process environment as an [`OsString`].
#[must_use]
pub fn var_os(suffix: &str) -> Option<OsString> {
    std::env::var_os(var_name(suffix))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_canonical_prefix_names() {
        assert_eq!(PREFIX, "OPENSECOND_");
        assert_eq!(var_name("LISTEN"), "OPENSECOND_LISTEN");
        assert_eq!(var_name("RUNNER_HOME"), "OPENSECOND_RUNNER_HOME");
    }

    #[test]
    fn matches_only_non_empty_canonical_prefix() {
        assert!(is_prefixed("OPENSECOND_LISTEN"));
        assert!(is_prefixed("OPENSECOND_LOG"));
        assert!(!is_prefixed("OPENSECOND_"));
        assert!(!is_prefixed("EMBERHUT_LISTEN"));
        assert!(!is_prefixed("MY_OPENSECOND_LOG"));
        assert!(!is_prefixed("opensecond_log"));
    }

    #[test]
    fn lookup_ignores_legacy_prefix_variables() {
        // Confirm missing canonical variable returns None without any legacy fallback.
        assert_eq!(var("ENV_CRATE_ABSENT_TEST"), None);
        assert_eq!(var_os("ENV_CRATE_ABSENT_TEST"), None);
    }
}
