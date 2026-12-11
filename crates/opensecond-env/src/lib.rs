//! The environment variables of installs from before the rename (Emberhut is now OpenSecond).
//!
//! Every setting was `EMBERHUT_*` and is `OPENSECOND_*` now. A service file, a shell profile or
//! a container that still sets the old name keeps working: at start-up, before anything reads
//! the environment, each binary calls [`adopt`], which copies every `EMBERHUT_<rest>` to
//! `OPENSECOND_<rest>` when that one is unset. The new name always wins, and nothing is ever
//! removed, so a child process that still reads the old name sees it too. The binary then logs
//! [`warning`] once, naming the variables to rename.
//!
//! [`legacy_pairs`] is the same choice without touching the process, for tests.

use std::ffi::{OsStr, OsString};

/// The prefix every setting had before the rename.
pub const LEGACY_PREFIX: &str = "EMBERHUT_";

/// The prefix every setting has now.
pub const PREFIX: &str = "OPENSECOND_";

/// A variable set under its old name only: what [`adopt`] copies.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Adopted {
    /// The old name, `EMBERHUT_<rest>`.
    pub legacy: String,
    /// The new name, `OPENSECOND_<rest>`.
    pub current: String,
    /// The value, as the old name had it.
    pub value: OsString,
}

/// Of `vars` (the environment, as [`std::env::vars_os`] gives it), the `EMBERHUT_*` variables
/// whose `OPENSECOND_*` name is not set, sorted by name. A name that isn't UTF-8 is skipped.
#[must_use]
pub fn legacy_pairs(vars: impl IntoIterator<Item = (OsString, OsString)>) -> Vec<Adopted> {
    let vars: Vec<(OsString, OsString)> = vars.into_iter().collect();
    let is_set = |name: &str| {
        vars.iter()
            .any(|(key, _)| key.as_os_str() == OsStr::new(name))
    };
    let mut found: Vec<Adopted> = vars
        .iter()
        .filter_map(|(key, value)| {
            let rest = key.to_str()?.strip_prefix(LEGACY_PREFIX)?;
            if rest.is_empty() {
                return None;
            }
            let current = format!("{PREFIX}{rest}");
            (!is_set(&current)).then(|| Adopted {
                legacy: format!("{LEGACY_PREFIX}{rest}"),
                current,
                value: value.clone(),
            })
        })
        .collect();
    found.sort_by(|a, b| a.legacy.cmp(&b.legacy));
    found
}

/// Copies every `EMBERHUT_*` variable to its `OPENSECOND_*` name when that one is unset, and
/// returns what it copied (empty when nothing was).
///
/// # Safety
///
/// It writes the process environment ([`std::env::set_var`]): call it first thing in `main`,
/// before any other thread is started (an async runtime included) and before anything reads
/// the environment.
#[expect(
    unsafe_code,
    reason = "setting a variable is sound only before other threads start; the caller promises that"
)]
#[must_use]
pub unsafe fn adopt() -> Vec<Adopted> {
    let found = legacy_pairs(std::env::vars_os());
    for each in &found {
        // SAFETY: the caller promises no other thread runs yet (this function's contract).
        unsafe { std::env::set_var(&each.current, &each.value) };
    }
    found
}

/// The one deprecation line for what [`adopt`] copied, or `None` when it copied nothing.
#[must_use]
pub fn warning(adopted: &[Adopted]) -> Option<String> {
    if adopted.is_empty() {
        return None;
    }
    let names: Vec<String> = adopted
        .iter()
        .map(|each| format!("{} -> {}", each.legacy, each.current))
        .collect();
    Some(format!(
        "EMBERHUT_* environment variables are deprecated since the rename to OpenSecond; read \
         them under their new names for now, rename them: {}",
        names.join(", ")
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(pairs: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pairs
            .iter()
            .map(|(k, v)| (OsString::from(k), OsString::from(v)))
            .collect()
    }

    #[test]
    fn an_old_name_alone_is_read_under_the_new_one() {
        let found = legacy_pairs(env(&[
            ("EMBERHUT_LISTEN", "0.0.0.0:18990"),
            ("PATH", "/usr/bin"),
        ]));
        assert_eq!(
            found,
            vec![Adopted {
                legacy: "EMBERHUT_LISTEN".into(),
                current: "OPENSECOND_LISTEN".into(),
                value: OsString::from("0.0.0.0:18990"),
            }]
        );
    }

    #[test]
    fn the_new_name_wins_even_when_empty() {
        let found = legacy_pairs(env(&[
            ("EMBERHUT_LISTEN", "0.0.0.0:18990"),
            ("OPENSECOND_LISTEN", "127.0.0.1:18990"),
            ("EMBERHUT_RELAY", "wss://relay.example"),
            ("OPENSECOND_RELAY", ""),
        ]));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn only_the_prefix_counts() {
        let found = legacy_pairs(env(&[
            ("EMBERHUT_", "x"),
            ("MY_EMBERHUT_LOG", "debug"),
            ("EXPO_PUBLIC_EMBERHUT_LITE_URL", "https://lite.example"),
            ("emberhut_log", "debug"),
        ]));
        assert!(found.is_empty(), "{found:?}");
    }

    #[test]
    fn the_warning_names_each_variable_once_in_order() {
        let found = legacy_pairs(env(&[
            ("EMBERHUT_RUNNER_LOG", "debug"),
            ("EMBERHUT_LOG", "info"),
        ]));
        let line = warning(&found).unwrap_or_default();
        assert!(
            line.ends_with(
                "EMBERHUT_LOG -> OPENSECOND_LOG, EMBERHUT_RUNNER_LOG -> OPENSECOND_RUNNER_LOG"
            ),
            "{line}"
        );
        assert_eq!(warning(&[]), None);
    }

    #[test]
    #[expect(
        unsafe_code,
        reason = "this test's process sets a variable no other test reads; nextest runs each test in its own process"
    )]
    fn adopt_sets_the_new_name_and_keeps_the_old_one() {
        let legacy = "EMBERHUT_ENV_CRATE_SELF_TEST";
        let current = "OPENSECOND_ENV_CRATE_SELF_TEST";
        // SAFETY: nextest runs every test in its own process, and this one starts no threads.
        unsafe { std::env::set_var(legacy, "kept") };
        // SAFETY: as above.
        let adopted = unsafe { adopt() };
        assert!(adopted.iter().any(|each| each.current == current));
        assert_eq!(std::env::var(current).as_deref(), Ok("kept"));
        assert_eq!(std::env::var(legacy).as_deref(), Ok("kept"));
    }
}
