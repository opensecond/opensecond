//! Pure, read-only discovery of local Chromium-family browser profiles (`Local State`
//! `profile.info_cache`) across macOS, Linux, and Windows, plus cross-referencing against
//! paired Chrome extension profiles.
//!
//! Only display name, profile directory key, signed-in account email (when present), and
//! active/default markers are extracted; cookies, tokens, passwords, and encryption keys are
//! never touched or represented.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// Chromium-family browser flavors scanned for `Local State`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "kebab-case"))]
pub enum BrowserFamily {
    /// Google Chrome.
    Chrome,
    /// Chromium.
    Chromium,
    /// Brave Browser.
    Brave,
    /// Arc.
    Arc,
}

impl BrowserFamily {
    /// Wire identifier for this browser (`"chrome"`, `"chromium"`, `"brave"`, `"arc"`).
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Chrome => "chrome",
            Self::Chromium => "chromium",
            Self::Brave => "brave",
            Self::Arc => "arc",
        }
    }

    /// Human-friendly browser display name.
    #[must_use]
    pub const fn label(&self) -> &'static str {
        match self {
            Self::Chrome => "Google Chrome",
            Self::Chromium => "Chromium",
            Self::Brave => "Brave",
            Self::Arc => "Arc",
        }
    }
}

/// Operating system layout used to locate browser `Local State` files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetOs {
    /// macOS (`~/Library/Application Support/...`).
    MacOs,
    /// Linux (`$XDG_CONFIG_HOME` or `~/.config/...`).
    Linux,
    /// Windows (`%LOCALAPPDATA%` or `~/AppData/Local/...`).
    Windows,
}

/// Current compilation target's operating system, or `None` on unsupported platforms.
#[must_use]
pub const fn current_os() -> Option<TargetOs> {
    if cfg!(target_os = "macos") {
        Some(TargetOs::MacOs)
    } else if cfg!(target_os = "linux") {
        Some(TargetOs::Linux)
    } else if cfg!(target_os = "windows") {
        Some(TargetOs::Windows)
    } else {
        None
    }
}

/// A candidate `Local State` path for a specific browser family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalStateCandidate {
    /// Browser flavor this path belongs to.
    pub browser: BrowserFamily,
    /// Expected path to the browser's `Local State` JSON file.
    pub path: PathBuf,
}

/// Returns candidate `Local State` file paths for `os` given a home directory and optional
/// platform config directories (`XDG_CONFIG_HOME` on Linux, `LOCALAPPDATA` on Windows).
#[must_use]
pub fn local_state_candidates(
    os: TargetOs,
    home: &Path,
    xdg_config_home: Option<&Path>,
    local_app_data: Option<&Path>,
) -> Vec<LocalStateCandidate> {
    match os {
        TargetOs::MacOs => {
            let base = home.join("Library").join("Application Support");
            vec![
                LocalStateCandidate {
                    browser: BrowserFamily::Chrome,
                    path: base.join("Google").join("Chrome").join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Chromium,
                    path: base.join("Chromium").join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Brave,
                    path: base
                        .join("BraveSoftware")
                        .join("Brave-Browser")
                        .join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Arc,
                    path: base.join("Arc").join("User Data").join("Local State"),
                },
            ]
        }
        TargetOs::Linux => {
            let base = xdg_config_home
                .filter(|p| !p.as_os_str().is_empty())
                .map_or_else(|| home.join(".config"), Path::to_path_buf);
            vec![
                LocalStateCandidate {
                    browser: BrowserFamily::Chrome,
                    path: base.join("google-chrome").join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Chromium,
                    path: base.join("chromium").join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Brave,
                    path: base
                        .join("BraveSoftware")
                        .join("Brave-Browser")
                        .join("Local State"),
                },
            ]
        }
        TargetOs::Windows => {
            let base = local_app_data
                .filter(|p| !p.as_os_str().is_empty())
                .map_or_else(|| home.join("AppData").join("Local"), Path::to_path_buf);
            vec![
                LocalStateCandidate {
                    browser: BrowserFamily::Chrome,
                    path: base
                        .join("Google")
                        .join("Chrome")
                        .join("User Data")
                        .join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Chromium,
                    path: base.join("Chromium").join("User Data").join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Brave,
                    path: base
                        .join("BraveSoftware")
                        .join("Brave-Browser")
                        .join("User Data")
                        .join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Arc,
                    path: base
                        .join("Packages")
                        .join("TheBrowserCompany.Arc_ttt1ap7aakyb4")
                        .join("LocalCache")
                        .join("Local")
                        .join("Arc")
                        .join("User Data")
                        .join("Local State"),
                },
                LocalStateCandidate {
                    browser: BrowserFamily::Arc,
                    path: base.join("Arc").join("User Data").join("Local State"),
                },
            ]
        }
    }
}

/// Safe metadata about a single discovered local browser profile.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "camelCase"))]
pub struct DiscoveredBrowserProfile {
    /// Browser identifier (`"chrome"`, `"chromium"`, `"brave"`, `"arc"`).
    pub browser: String,
    /// Human-readable browser label.
    pub browser_label: String,
    /// Chromium profile directory key (`"Default"`, `"Profile 1"`, etc.).
    pub profile_dir: String,
    /// Display name shown for this profile.
    pub name: String,
    /// Signed-in Google/GAIA account email if recorded in `Local State`.
    #[cfg_attr(
        feature = "serde",
        serde(default, skip_serializing_if = "Option::is_none")
    )]
    pub gaia_email: Option<String>,
    /// Whether this profile is currently active/last used according to `Local State`.
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_active: bool,
    /// Whether this is the primary `"Default"` profile directory.
    #[cfg_attr(feature = "serde", serde(default))]
    pub is_default: bool,
}

fn non_empty_str(value: Option<&Value>) -> Option<String> {
    value
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn flag_is_true(value: Option<&Value>) -> bool {
    value.and_then(Value::as_bool) == Some(true)
}

/// Parses a Chromium/Chrome/Brave/Arc `Local State` JSON document into sorted profile metadata.
///
/// Only `profile.info_cache` profile names, `user_name` (GAIA email), and `last_used` /
/// `last_active_profiles` markers are inspected; all secret, cookie, token, and `os_crypt`
/// sections are ignored.
///
/// # Errors
///
/// Returns `serde_json::Error` if `raw` is not valid JSON.
pub fn parse_local_state(
    browser: BrowserFamily,
    raw: &str,
) -> Result<Vec<DiscoveredBrowserProfile>, serde_json::Error> {
    let root: Value = serde_json::from_str(raw)?;
    let Some(profile_obj) = root.get("profile").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };
    let last_used = non_empty_str(profile_obj.get("last_used"));
    let last_active: Vec<String> = profile_obj
        .get("last_active_profiles")
        .and_then(Value::as_array)
        .map_or_default(|items| {
            items
                .iter()
                .filter_map(|v| non_empty_str(Some(v)))
                .collect()
        });

    let Some(cache) = profile_obj.get("info_cache").and_then(Value::as_object) else {
        return Ok(Vec::new());
    };

    // Sort deterministically by active -> default -> lowercase display name -> directory key.
    let mut entries: BTreeMap<String, &serde_json::Map<String, Value>> = BTreeMap::new();
    for (dir_key, entry_val) in cache {
        if let Some(obj) = entry_val.as_object() {
            entries.insert(dir_key.clone(), obj);
        }
    }

    let mut out = Vec::new();
    for (profile_dir, entry) in entries {
        let trimmed_dir = profile_dir.trim();
        if trimmed_dir.is_empty()
            || trimmed_dir == "System Profile"
            || trimmed_dir == "Guest Profile"
            || flag_is_true(entry.get("is_ephemeral"))
            || flag_is_true(entry.get("is_omitted_from_profile_list"))
        {
            continue;
        }
        let name = non_empty_str(entry.get("name"))
            .or_else(|| non_empty_str(entry.get("shortcut_name")))
            .or_else(|| non_empty_str(entry.get("gaia_name")))
            .unwrap_or_else(|| trimmed_dir.to_owned());
        let gaia_email = non_empty_str(entry.get("user_name")).filter(|s| s.contains('@'));
        let is_default = trimmed_dir == "Default";
        let is_active = last_used.as_deref() == Some(trimmed_dir)
            || last_active.iter().any(|p| p == trimmed_dir);

        out.push(DiscoveredBrowserProfile {
            browser: browser.as_str().to_owned(),
            browser_label: browser.label().to_owned(),
            profile_dir: trimmed_dir.to_owned(),
            name,
            gaia_email,
            is_active,
            is_default,
        });
    }

    out.sort_by(|a, b| {
        b.is_active
            .cmp(&a.is_active)
            .then_with(|| b.is_default.cmp(&a.is_default))
            .then_with(|| {
                a.name
                    .to_ascii_lowercase()
                    .cmp(&b.name.to_ascii_lowercase())
            })
            .then_with(|| a.profile_dir.cmp(&b.profile_dir))
    });

    Ok(out)
}

/// Summary of an already-paired Chrome extension profile, used to cross-reference discovered
/// local profiles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairedProfileRef {
    /// Server-assigned paired profile row id.
    pub id: i64,
    /// Short slug handle (`chrome:<name>` in agent prompts).
    pub name: String,
    /// User-facing label.
    pub label: String,
    /// Signed-in Google email reported by the extension, if known.
    pub email: Option<String>,
    /// Machine/runner name reported by the extension, if known.
    pub machine: Option<String>,
}

fn machines_conflict(discovered: Option<&str>, paired: Option<&str>) -> bool {
    matches!((discovered, paired), (Some(a), Some(b)) if !a.eq_ignore_ascii_case(b))
}

fn same_named_machine(discovered: Option<&str>, paired: Option<&str>) -> bool {
    matches!((discovered, paired), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
}

/// Matches a locally discovered browser profile against already-paired Chrome extension rows.
#[must_use]
pub fn match_paired<'a>(
    discovered: &DiscoveredBrowserProfile,
    machine: Option<&str>,
    paired: &'a [PairedProfileRef],
) -> Option<&'a PairedProfileRef> {
    let email = discovered.gaia_email.as_deref();
    let discovered_slug = crate::chrome::slug(&discovered.name);

    let mut candidates = paired
        .iter()
        .filter(|p| !machines_conflict(machine, p.machine.as_deref()));

    // 1. Exact same-machine + GAIA email match.
    if let Some(email) = email {
        if let Some(hit) = candidates.clone().find(|p| {
            same_named_machine(machine, p.machine.as_deref())
                && p.email
                    .as_deref()
                    .is_some_and(|pe| pe.eq_ignore_ascii_case(email))
        }) {
            return Some(hit);
        }
        // 2. Compatible-machine + GAIA email match.
        if let Some(hit) = candidates.clone().find(|p| {
            p.email
                .as_deref()
                .is_some_and(|pe| pe.eq_ignore_ascii_case(email))
        }) {
            return Some(hit);
        }
    }

    let name_matches = |p: &&PairedProfileRef| {
        discovered.name.eq_ignore_ascii_case(&p.label)
            || (!discovered_slug.is_empty() && discovered_slug == p.name)
    };

    // 3. Exact same-machine + display name/slug match.
    if let Some(hit) = candidates
        .clone()
        .find(|p| same_named_machine(machine, p.machine.as_deref()) && name_matches(p))
    {
        return Some(hit);
    }

    // 4. Compatible-machine + display name/slug match.
    candidates.find(name_matches)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_profile_local_state_and_skips_system_and_ephemeral() {
        let raw = r#"{
            "os_crypt": { "encrypted_key": "dpapi_super_secret" },
            "google": { "services": { "signin_token": "should_never_appear" } },
            "profile": {
                "last_used": "Profile 1",
                "last_active_profiles": ["Profile 1"],
                "info_cache": {
                    "Default": {
                        "name": "Personal",
                        "gaia_name": "Jordan",
                        "user_name": "jordan@example.com",
                        "is_ephemeral": false
                    },
                    "Profile 1": {
                        "name": "Work",
                        "shortcut_name": "Work Profile",
                        "user_name": "jordan@work.example.com"
                    },
                    "Guest Profile": {
                        "name": "Guest",
                        "is_ephemeral": true
                    },
                    "System Profile": {
                        "name": "System",
                        "is_omitted_from_profile_list": true
                    },
                    "Profile 2": {
                        "name": "Hidden",
                        "is_omitted_from_profile_list": true
                    }
                }
            }
        }"#;

        let profiles = parse_local_state(BrowserFamily::Chrome, raw).unwrap();
        assert_eq!(profiles.len(), 2);

        // Active Profile 1 sorts first, then Default.
        assert_eq!(profiles[0].profile_dir, "Profile 1");
        assert_eq!(profiles[0].name, "Work");
        assert_eq!(
            profiles[0].gaia_email.as_deref(),
            Some("jordan@work.example.com")
        );
        assert!(profiles[0].is_active);
        assert!(!profiles[0].is_default);
        assert_eq!(profiles[0].browser, "chrome");

        assert_eq!(profiles[1].profile_dir, "Default");
        assert_eq!(profiles[1].name, "Personal");
        assert_eq!(
            profiles[1].gaia_email.as_deref(),
            Some("jordan@example.com")
        );
        assert!(!profiles[1].is_active);
        assert!(profiles[1].is_default);

        let debug = format!("{profiles:?}");
        assert!(!debug.contains("encrypted_key"));
        assert!(!debug.contains("signin_token"));
    }

    #[test]
    fn corrupt_or_empty_local_state_returns_error() {
        assert!(parse_local_state(BrowserFamily::Chrome, "").is_err());
        assert!(parse_local_state(BrowserFamily::Brave, "{not-json").is_err());
        assert_eq!(
            parse_local_state(BrowserFamily::Chromium, "{}").unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn builds_platform_candidates_for_macos_linux_and_windows() {
        let mac = local_state_candidates(TargetOs::MacOs, Path::new("/Users/ada"), None, None);
        assert_eq!(mac.len(), 4);
        assert!(mac.iter().any(|c| {
            c.browser == BrowserFamily::Chrome
                && c.path
                    == Path::new("/Users/ada/Library/Application Support/Google/Chrome/Local State")
        }));
        assert!(mac.iter().any(|c| c.browser == BrowserFamily::Arc));

        let linux = local_state_candidates(
            TargetOs::Linux,
            Path::new("/home/example"),
            Some(Path::new("/tmp/xdg-cfg")),
            None,
        );
        assert_eq!(linux.len(), 3);
        assert_eq!(
            linux[0].path,
            Path::new("/tmp/xdg-cfg/google-chrome/Local State")
        );

        let win = local_state_candidates(
            TargetOs::Windows,
            Path::new("/Users/ada"),
            None,
            Some(Path::new("C:\\Users\\ada\\AppData\\Local")),
        );
        assert!(win.iter().any(|c| {
            c.browser == BrowserFamily::Chrome
                && c.path
                    == Path::new("C:\\Users\\ada\\AppData\\Local")
                        .join("Google")
                        .join("Chrome")
                        .join("User Data")
                        .join("Local State")
        }));
    }

    #[test]
    fn match_paired_prefers_same_machine_and_email_and_avoids_cross_machine_conflicts() {
        let discovered = DiscoveredBrowserProfile {
            browser: "chrome".to_owned(),
            browser_label: "Google Chrome".to_owned(),
            profile_dir: "Profile 1".to_owned(),
            name: "Work".to_owned(),
            gaia_email: Some("work@example.com".to_owned()),
            is_active: true,
            is_default: false,
        };
        let paired = vec![
            PairedProfileRef {
                id: 10,
                name: "work-old".to_owned(),
                label: "Old".to_owned(),
                email: Some("work@example.com".to_owned()),
                machine: Some("desktop".to_owned()),
            },
            PairedProfileRef {
                id: 11,
                name: "work".to_owned(),
                label: "Work".to_owned(),
                email: Some("WORK@example.com".to_owned()),
                machine: Some("laptop".to_owned()),
            },
        ];

        assert_eq!(
            match_paired(&discovered, Some("laptop"), &paired).map(|p| p.id),
            Some(11)
        );
        assert_eq!(
            match_paired(&discovered, Some("server"), &paired).map(|p| p.id),
            None
        );

        let label_only = DiscoveredBrowserProfile {
            gaia_email: None,
            ..discovered
        };
        assert_eq!(
            match_paired(&label_only, Some("laptop"), &paired).map(|p| p.id),
            Some(11)
        );
    }
}
