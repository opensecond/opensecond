//! Bounded, read-only discovery of local Chromium-family browser profiles (`Local State`)
//! on the runner host. Never logs or reads secrets, cookies, or tokens.

use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use opensecond_core::chrome_profiles::{
    DiscoveredBrowserProfile, TargetOs, current_os, local_state_candidates, parse_local_state,
};

/// Upper bound on a browser `Local State` JSON read (4 MiB).
const MAX_LOCAL_STATE_BYTES: u64 = 4 * 1024 * 1024;

fn read_bounded_regular_file(path: &Path) -> Option<String> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    if meta.len() > MAX_LOCAL_STATE_BYTES {
        tracing::debug!(
            size = meta.len(),
            "runner chrome discovery: skipping oversized Local State file"
        );
        return None;
    }
    let file = File::open(path).ok()?;
    let mut raw = String::new();
    let mut limited = file.take(MAX_LOCAL_STATE_BYTES.saturating_add(1));
    limited.read_to_string(&mut raw).ok()?;
    if raw.len() as u64 > MAX_LOCAL_STATE_BYTES {
        return None;
    }
    Some(raw)
}

/// Discovers local Chromium-family browser profiles using `home` on `os`.
#[must_use]
pub fn discover_in(
    os: TargetOs,
    home: &Path,
    xdg_config_home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<DiscoveredBrowserProfile> {
    let mut out = Vec::new();
    for candidate in local_state_candidates(os, home, xdg_config_home, local_app_data) {
        let Some(raw) = read_bounded_regular_file(&candidate.path) else {
            continue;
        };
        match parse_local_state(candidate.browser, &raw) {
            Ok(profiles) => out.extend(profiles),
            Err(error) => {
                tracing::debug!(
                    browser = candidate.browser.as_str(),
                    %error,
                    "runner chrome discovery: ignoring invalid Local State JSON"
                );
            }
        }
    }
    out
}

/// Discovers local Chromium-family browser profiles under `home` on the host operating system.
#[must_use]
pub fn discover(home: &Path) -> Vec<DiscoveredBrowserProfile> {
    let Some(os) = current_os() else {
        return Vec::new();
    };
    let xdg = std::env::var_os("XDG_CONFIG_HOME").map(std::path::PathBuf::from);
    let local_app_data = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from);
    discover_in(os, home, xdg.as_deref(), local_app_data.as_deref())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn discovers_chrome_and_skips_missing_corrupt_and_oversized_files() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path();
        let chrome_dir = home.join(".config").join("google-chrome");
        std::fs::create_dir_all(&chrome_dir).unwrap();
        std::fs::write(
            chrome_dir.join("Local State"),
            r#"{
                "profile": {
                    "last_used": "Default",
                    "info_cache": {
                        "Default": { "name": "Personal", "user_name": "ada@example.com" }
                    }
                }
            }"#,
        )
        .unwrap();

        // Corrupt Brave Local State should be skipped silently without failing Chrome.
        let brave_dir = home
            .join(".config")
            .join("BraveSoftware")
            .join("Brave-Browser");
        std::fs::create_dir_all(&brave_dir).unwrap();
        std::fs::write(brave_dir.join("Local State"), "{corrupt").unwrap();

        // Oversized Chromium Local State should be skipped cleanly.
        let chromium_dir = home.join(".config").join("chromium");
        std::fs::create_dir_all(&chromium_dir).unwrap();
        let oversized = vec![b' '; usize::try_from(MAX_LOCAL_STATE_BYTES).unwrap() + 8];
        std::fs::write(chromium_dir.join("Local State"), oversized).unwrap();

        let profiles = discover_in(TargetOs::Linux, home, None, None);
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].browser, "chrome");
        assert_eq!(profiles[0].name, "Personal");
        assert_eq!(profiles[0].gaia_email.as_deref(), Some("ada@example.com"));
        assert!(profiles[0].is_active);
        assert!(profiles[0].is_default);
    }
}
