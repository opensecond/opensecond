//! Auto-probing host capability scanner for `opensecond-runner`.
//!
//! Probes what this machine actually offers (`cargo`, `node`, `pnpm`, `dotnet`, `docker`,
//! `browser`, `webkit`, `android-sdk`, `xcode`, hardware `gpu`, `gh-push`, `os:<platform>`,
//! `arch:<arch>`) at startup and periodically in the background, without relying on hand-written
//! static tags. Every check returns `{ ok, why, checkedAt }` with reasons safely truncated to
//! at most 200 Unicode characters.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::Duration;

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use tokio::process::Command;

/// Default interval between background capability refreshes (3 minutes).
pub const CAPS_REFRESH_EVERY: Duration = Duration::from_secs(180);

/// Maximum wall time for any single external probe command.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);

/// Maximum character length of a probe reason string.
const MAX_WHY_CHARS: usize = 200;

/// Browser cache size threshold (6 GiB) above which the `browser` probe appends a size warning.
const BROWSER_CACHE_WARN_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// Result of probing one capability on this host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityProbeEntry {
    /// Whether this machine currently offers the capability.
    pub ok: bool,
    /// Human-readable reason explaining what was found or what is missing.
    pub why: String,
    /// RFC 3339 UTC timestamp when the probe ran.
    pub checked_at: String,
}

/// Complete capability map keyed by strictly lowercase capability tag.
pub type CapabilityMap = BTreeMap<String, CapabilityProbeEntry>;

/// Environment inputs for capability probing (injectable in unit tests so tests never inspect the
/// real host profile).
#[derive(Debug, Clone)]
pub struct ProbeEnv {
    /// User home directory used to resolve default SDK and browser cache paths.
    pub home: PathBuf,
    /// Optional explicit `PLAYWRIGHT_BROWSERS_PATH`.
    pub playwright_browsers_path: Option<PathBuf>,
    /// Optional explicit `ANDROID_HOME` or `ANDROID_SDK_ROOT`.
    pub android_home: Option<PathBuf>,
    /// Optional explicit `JAVA_HOME`.
    pub java_home: Option<PathBuf>,
    /// Whether external CLI probes (`cargo`, `node`, `docker`, `gh`, `nvidia-smi`, etc.) are run.
    pub run_commands: bool,
}

impl ProbeEnv {
    /// Builds a [`ProbeEnv`] from the current process environment and `user_home`.
    #[must_use]
    pub fn from_host(user_home: PathBuf) -> Self {
        let env_path = |key: &str| {
            std::env::var_os(key)
                .filter(|v| !v.is_empty())
                .map(PathBuf::from)
        };
        Self {
            home: user_home,
            playwright_browsers_path: env_path("PLAYWRIGHT_BROWSERS_PATH"),
            android_home: env_path("ANDROID_HOME").or_else(|| env_path("ANDROID_SDK_ROOT")),
            java_home: env_path("JAVA_HOME"),
            run_commands: true,
        }
    }
}

/// Shared, thread-safe cache of the latest probed host capabilities.
#[derive(Debug, Clone, Default)]
pub struct CapabilitiesStore {
    inner: Arc<RwLock<CapabilityMap>>,
}

impl CapabilitiesStore {
    /// Creates an empty [`CapabilitiesStore`].
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the stored capability map.
    pub fn replace(&self, map: CapabilityMap) {
        if let Ok(mut guard) = self.inner.write() {
            *guard = map;
        }
    }

    /// Returns a cloned snapshot of all probed capabilities.
    #[must_use]
    pub fn snapshot(&self) -> CapabilityMap {
        self.inner.read().map_or_default(|guard| guard.clone())
    }
}

/// Runs all host capability checks under `env`.
pub async fn probe_all(env: &ProbeEnv) -> CapabilityMap {
    let checked_at = now_rfc3339();
    let mut map = CapabilityMap::new();

    let platform = host_platform_tag();
    map.insert(
        format!("os:{platform}"),
        entry(true, &format!("host OS {platform}"), &checked_at),
    );
    map.insert(
        format!("arch:{}", std::env::consts::ARCH),
        entry(
            true,
            &format!("host arch {}", std::env::consts::ARCH),
            &checked_at,
        ),
    );

    let (browser, webkit) = probe_playwright(env);
    map.insert(
        "browser".to_owned(),
        entry(browser.0, &browser.1, &checked_at),
    );
    map.insert("webkit".to_owned(), entry(webkit.0, &webkit.1, &checked_at));

    let android = probe_android_sdk(env).await;
    map.insert(
        "android-sdk".to_owned(),
        entry(android.0, &android.1, &checked_at),
    );

    if env.run_commands {
        let (cargo, node, pnpm, dotnet, docker, xcode, gpu, gh_push) = tokio::join!(
            probe_cli_version("cargo", &["--version"]),
            probe_cli_version("node", &["--version"]),
            probe_cli_version("pnpm", &["--version"]),
            probe_dotnet(),
            probe_docker(),
            probe_xcode(),
            probe_gpu(),
            probe_gh_push(),
        );
        map.insert("cargo".to_owned(), entry(cargo.0, &cargo.1, &checked_at));
        map.insert("node".to_owned(), entry(node.0, &node.1, &checked_at));
        map.insert("pnpm".to_owned(), entry(pnpm.0, &pnpm.1, &checked_at));
        map.insert("dotnet".to_owned(), entry(dotnet.0, &dotnet.1, &checked_at));
        map.insert("docker".to_owned(), entry(docker.0, &docker.1, &checked_at));
        map.insert("xcode".to_owned(), entry(xcode.0, &xcode.1, &checked_at));
        map.insert("gpu".to_owned(), entry(gpu.0, &gpu.1, &checked_at));
        map.insert(
            "gh-push".to_owned(),
            entry(gh_push.0, &gh_push.1, &checked_at),
        );
    }

    map
}

fn entry(ok: bool, why: &str, checked_at: &str) -> CapabilityProbeEntry {
    CapabilityProbeEntry {
        ok,
        why: truncate_why(why),
        checked_at: checked_at.to_owned(),
    }
}

const fn host_platform_tag() -> &'static str {
    std::env::consts::OS
}

fn now_rfc3339() -> String {
    Timestamp::now()
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
}

/// Truncates a diagnostic reason to at most `MAX_WHY_CHARS` Unicode scalar values.
#[must_use]
pub fn truncate_why(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.chars().count() <= MAX_WHY_CHARS {
        return trimmed.to_owned();
    }
    let keep = MAX_WHY_CHARS.saturating_sub(1);
    let mut out: String = trimmed.chars().take(keep).collect();
    out.push('…');
    out
}

/// Shortens long paths (>60 chars) keeping the trailing segment so the missing leaf is visible.
#[must_use]
pub fn shorten_path(path: &Path) -> String {
    let text = path.display().to_string();
    let count = text.chars().count();
    if count <= 60 {
        return text;
    }
    let tail: String = text.chars().skip(count.saturating_sub(59)).collect();
    format!("…{tail}")
}

fn default_playwright_cache(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Caches/ms-playwright")
    } else if cfg!(target_os = "windows") {
        home.join("AppData/Local/ms-playwright")
    } else {
        home.join(".cache/ms-playwright")
    }
}

fn probe_playwright(env: &ProbeEnv) -> ((bool, String), (bool, String)) {
    let cache = env
        .playwright_browsers_path
        .clone()
        .unwrap_or_else(|| default_playwright_cache(&env.home));
    if !cache.is_dir() {
        let short = shorten_path(&cache);
        let msg = format!("no Playwright cache at {short}");
        return ((false, msg.clone()), (false, msg));
    }

    let mut chromium_revs = Vec::new();
    let mut webkit_revs = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&cache) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let path = entry.path();
            if !path.is_dir() {
                continue;
            }
            if !path.join("INSTALLATION_COMPLETE").is_file() {
                continue;
            }
            if name.starts_with("chromium-") || name.starts_with("chromium_headless_shell-") {
                chromium_revs.push(name);
            } else if name.starts_with("webkit-") {
                webkit_revs.push(name);
            }
        }
    }
    chromium_revs.sort();
    webkit_revs.sort();

    let browser = if let Some(latest) = chromium_revs.last() {
        let bytes = dir_size_bounded(&cache, 10_000);
        if bytes > BROWSER_CACHE_WARN_BYTES {
            #[expect(clippy::cast_precision_loss, reason = "display-only GiB formatting")]
            let gib = (bytes as f64) / (1024.0 * 1024.0 * 1024.0);
            (
                true,
                format!(
                    "{latest} (browsers take {gib:.1} GB in {})",
                    shorten_path(&cache)
                ),
            )
        } else {
            (true, format!("{latest} in {}", shorten_path(&cache)))
        }
    } else {
        (
            false,
            format!("no installed chromium in {}", shorten_path(&cache)),
        )
    };

    let webkit = if let Some(latest) = webkit_revs.last() {
        (true, format!("{latest} in {}", shorten_path(&cache)))
    } else {
        (
            false,
            format!("no installed webkit in {}", shorten_path(&cache)),
        )
    };

    (browser, webkit)
}

fn dir_size_bounded(root: &Path, max_entries: usize) -> u64 {
    let mut total = 0u64;
    let mut seen = 0usize;
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            seen += 1;
            if seen > max_entries {
                return total;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_file() {
                total = total.saturating_add(meta.len());
            } else if meta.is_dir() {
                stack.push(entry.path());
            }
        }
    }
    total
}

fn default_android_sdk(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Android/sdk")
    } else if cfg!(target_os = "windows") {
        home.join("AppData/Local/Android/Sdk")
    } else {
        home.join("Android/Sdk")
    }
}

async fn probe_android_sdk(env: &ProbeEnv) -> (bool, String) {
    let sdk = env
        .android_home
        .clone()
        .unwrap_or_else(|| default_android_sdk(&env.home));
    let adb_name = if cfg!(windows) { "adb.exe" } else { "adb" };
    let adb = sdk.join("platform-tools").join(adb_name);
    if !adb.is_file() {
        return (false, format!("no adb in {}", shorten_path(&sdk)));
    }
    let has_platform = dir_has_entry(&sdk.join("platforms"));
    if !has_platform {
        return (false, format!("no platform in {}", shorten_path(&sdk)));
    }
    let has_build_tools = dir_has_entry(&sdk.join("build-tools"));
    if !has_build_tools {
        return (false, format!("no build-tools in {}", shorten_path(&sdk)));
    }

    let java_bin = env.java_home.as_ref().map(|h| {
        h.join("bin")
            .join(if cfg!(windows) { "java.exe" } else { "java" })
    });
    if let Some(ref bin) = java_bin
        && !bin.is_file()
    {
        return (
            false,
            format!("JAVA_HOME missing java at {}", shorten_path(bin)),
        );
    }
    if env.run_commands {
        let java_cmd = java_bin
            .as_ref()
            .map_or_else(|| "java".to_owned(), |p| p.display().to_string());
        let (ok, _) = run_probe(&java_cmd, &["-version"]).await;
        if !ok {
            return (false, "no working JDK found".to_owned());
        }
    }
    (true, format!("SDK ready at {}", shorten_path(&sdk)))
}

fn dir_has_entry(dir: &Path) -> bool {
    std::fs::read_dir(dir)
        .ok()
        .and_then(|mut it| it.next())
        .is_some()
}

async fn run_probe(program: &str, args: &[&str]) -> (bool, String) {
    let mut cmd = Command::new(program);
    cmd.args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());

    let Ok(output) = tokio::time::timeout(PROBE_TIMEOUT, cmd.output()).await else {
        return (
            false,
            format!("{program} timed out after {}s", PROBE_TIMEOUT.as_secs()),
        );
    };
    let Ok(out) = output else {
        return (false, format!("{program} not found"));
    };
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    let first_line = stdout
        .lines()
        .chain(stderr.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("")
        .to_owned();
    if out.status.success() {
        (
            true,
            if first_line.is_empty() {
                "ok".to_owned()
            } else {
                first_line
            },
        )
    } else {
        let why = if first_line.is_empty() {
            format!("{program} exited {}", out.status.code().unwrap_or(-1))
        } else {
            first_line
        };
        (false, why)
    }
}

async fn probe_cli_version(program: &str, args: &[&str]) -> (bool, String) {
    run_probe(program, args).await
}

async fn probe_dotnet() -> (bool, String) {
    let (ok, line) = run_probe("dotnet", &["--list-sdks"]).await;
    if ok && !line.is_empty() && line != "ok" {
        (true, format!("SDK {line}"))
    } else if ok {
        (false, "dotnet installed with no SDKs".to_owned())
    } else {
        (false, line)
    }
}

async fn probe_docker() -> (bool, String) {
    let (ok, line) = run_probe("docker", &["info", "--format", "{{.ServerVersion}}"]).await;
    if ok {
        (true, format!("docker {line}"))
    } else {
        (false, line)
    }
}

async fn probe_xcode() -> (bool, String) {
    if !cfg!(target_os = "macos") {
        return (false, "not macOS".to_owned());
    }
    let (sel_ok, sel_out) = run_probe("xcode-select", &["-p"]).await;
    if !sel_ok {
        return (false, sel_out);
    }
    let (ver_ok, ver_out) = run_probe("xcodebuild", &["-version"]).await;
    if ver_ok {
        (true, ver_out)
    } else {
        (false, ver_out)
    }
}

async fn probe_gpu() -> (bool, String) {
    let (nv_ok, nv_out) = run_probe("nvidia-smi", &["-L"]).await;
    if nv_ok && nv_out.contains("GPU ") {
        return (true, nv_out);
    }
    #[cfg(target_os = "macos")]
    {
        let (ok, out) = run_probe("system_profiler", &["SPDisplaysDataType"]).await;
        if ok && out.contains("Metal") {
            return (true, "Apple Metal GPU".to_owned());
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(entries) = std::fs::read_dir("/dev/dri") {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("renderD") {
                    let driver_link = format!("/sys/class/drm/{name}/device/driver");
                    if let Ok(target) = std::fs::read_link(&driver_link)
                        && let Some(driver) = target.file_name().and_then(|n| n.to_str())
                        && driver != "llvmpipe"
                    {
                        return (true, format!("DRM render node {name} ({driver})"));
                    }
                }
            }
        }
    }
    (false, "no hardware GPU detected".to_owned())
}

async fn probe_gh_push() -> (bool, String) {
    let (ok, out) = run_probe("gh", &["auth", "status"]).await;
    if ok {
        (true, "gh authenticated".to_owned())
    } else {
        (false, format!("gh not logged in: {out}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn fixture_env_probes_playwright_and_android_without_reading_host_profile() {
        let dir = tempfile::tempdir().expect("tempdir");
        let pw_dir = dir.path().join("pw");
        let chromium = pw_dir.join("chromium-1155");
        std::fs::create_dir_all(&chromium).expect("mkdir");
        std::fs::write(chromium.join("INSTALLATION_COMPLETE"), b"").expect("marker");

        let sdk = dir.path().join("sdk");
        std::fs::create_dir_all(sdk.join("platform-tools")).expect("mkdir");
        std::fs::write(
            sdk.join("platform-tools")
                .join(if cfg!(windows) { "adb.exe" } else { "adb" }),
            b"stub",
        )
        .expect("adb");
        std::fs::create_dir_all(sdk.join("platforms/android-35")).expect("platform");
        std::fs::create_dir_all(sdk.join("build-tools/35.0.0")).expect("build-tools");

        let env = ProbeEnv {
            home: dir.path().to_path_buf(),
            playwright_browsers_path: Some(pw_dir),
            android_home: Some(sdk),
            java_home: None,
            run_commands: false,
        };
        let caps = probe_all(&env).await;
        assert!(caps.get("browser").is_some_and(|c| c.ok));
        assert!(caps.get("webkit").is_some_and(|c| !c.ok));
        assert!(caps.get("android-sdk").is_some_and(|c| c.ok));
    }

    #[test]
    fn shorten_path_preserves_trailing_leaf() {
        let long = PathBuf::from(
            "/a/very/deep/nested/folder/structure/that/exceeds/sixty/characters/final-leaf",
        );
        let short = shorten_path(&long);
        assert!(short.starts_with('…'));
        assert!(short.ends_with("final-leaf"));
        assert!(short.chars().count() <= 60);
    }
}
