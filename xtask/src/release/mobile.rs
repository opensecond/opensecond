//! Shared helpers for mobile release builds (`release android`, `release ios`, `release mobile`).

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use anyhow::{Context as _, bail, ensure};
use clap::Args;

use crate::release::android::{self, AndroidArgs, AndroidPlan, DEFAULT_ABIS};
use crate::release::feed::{digest, hex};
use crate::release::ios::{
    self, DEFAULT_CONFIGURATION, DEFAULT_EXPORT_METHOD, DEFAULT_SCHEME, IosArgs, IosPlan,
};
use crate::release::mobile_release::{MobileRelease, ReleaseSource};
use crate::release::notes::plain_notes;
use crate::say;
use crate::workspace::Workspace;

/// The mobile app's bundle identifier and Android application ID.
pub(crate) const MOBILE_APP_ID: &str = "ai.opensecond.mobile";
/// Google Play's maximum release-notes character count.
pub(crate) const PLAY_MAX_NOTES: usize = 500;
/// TestFlight's "What to Test" maximum character count.
pub(crate) const TESTFLIGHT_MAX_NOTES: usize = 4_000;

/// Options of `cargo xtask release mobile`.
#[derive(Debug, Clone, PartialEq, Eq, Args)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is one independent command line switch"
)]
pub(crate) struct MobileArgs {
    /// What to build: a release tag, or a commit of main with its version.
    #[command(flatten)]
    pub(crate) source: ReleaseSource,

    /// Where the built artifacts and `.sha256` files are written (defaults to `target/bundle`).
    #[arg(long, value_name = "DIR")]
    pub(crate) out_dir: Option<PathBuf>,

    /// Extract and print plain release notes from `docs/releases/<name>.md` for the enabled stores.
    #[arg(long)]
    pub(crate) notes: bool,

    /// Skip building the Android AAB (build iOS only).
    #[arg(long, conflicts_with = "skip_ios")]
    pub(crate) skip_android: bool,

    /// Skip building the iOS IPA (build Android only).
    #[arg(long, conflicts_with = "skip_android")]
    pub(crate) skip_ios: bool,

    /// Path to the Android upload keystore `.properties` file.
    #[arg(
        long,
        value_name = "PATH",
        env = "OPENSECOND_ANDROID_KEYSTORE_PROPERTIES"
    )]
    pub(crate) keystore_properties: Option<PathBuf>,

    /// Optional path to Firebase `google-services.json` for FCM push notifications.
    #[arg(long, value_name = "PATH", env = "GOOGLE_SERVICES_FILE")]
    pub(crate) google_services: Option<PathBuf>,

    /// Comma-separated Android ABIs to include in the release AAB.
    #[arg(long, value_name = "LIST", default_value = DEFAULT_ABIS)]
    pub(crate) abis: String,

    /// Apple Developer Team ID (10 characters) for iOS signing.
    #[arg(long, value_name = "ID", env = "APPLE_TEAM_ID")]
    pub(crate) team_id: Option<String>,

    /// Xcode scheme to archive for iOS.
    #[arg(long, value_name = "NAME", default_value = DEFAULT_SCHEME)]
    pub(crate) scheme: String,

    /// Xcode build configuration to archive for iOS.
    #[arg(long, value_name = "NAME", default_value = DEFAULT_CONFIGURATION)]
    pub(crate) configuration: String,

    /// `ExportOptions.plist` export method (`app-store-connect`, `ad-hoc`, `development`, `enterprise`).
    #[arg(long, value_name = "METHOD", default_value = DEFAULT_EXPORT_METHOD)]
    pub(crate) export_method: String,

    /// Provisioning profile name or UUID (switches export signing style from automatic to manual).
    #[arg(long, value_name = "NAME")]
    pub(crate) provisioning_profile: Option<String>,

    /// Upload the exported iOS `.ipa` to TestFlight with `xcrun altool`.
    #[arg(long)]
    pub(crate) upload: bool,

    /// App Store Connect API key `.p8` file (`AuthKey_<id>.p8`), read in place for `--upload`.
    #[arg(long, value_name = "PATH", env = "OPENSECOND_ASC_KEY")]
    pub(crate) asc_key: Option<PathBuf>,

    /// App Store Connect API key ID, for `--upload`.
    #[arg(long, value_name = "ID", env = "OPENSECOND_ASC_KEY_ID")]
    pub(crate) asc_key_id: Option<String>,

    /// App Store Connect API issuer UUID, for `--upload`.
    #[arg(long, value_name = "UUID", env = "OPENSECOND_ASC_ISSUER")]
    pub(crate) asc_issuer: Option<String>,

    /// Apple ID email for keychain-based `--upload`.
    #[arg(long, value_name = "EMAIL", env = "OPENSECOND_APPLE_ID")]
    pub(crate) apple_id: Option<String>,

    /// Login keychain item name for keychain-based `--upload` (`@keychain:<name>`).
    #[arg(long, value_name = "NAME", env = "OPENSECOND_ASC_KEYCHAIN_ITEM")]
    pub(crate) keychain_item: Option<String>,
}

/// Checked mobile release plan covering Android, iOS, or both.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MobilePlan {
    /// Planned Android AAB build, if not skipped.
    pub(crate) android: Option<AndroidPlan>,
    /// Planned iOS IPA build, if not skipped.
    pub(crate) ios: Option<IosPlan>,
}

impl MobileArgs {
    /// Checks options for every enabled platform before any build starts.
    ///
    /// # Errors
    ///
    /// Fails when iOS is requested off macOS or any enabled platform lacks valid options.
    pub(crate) fn plan(
        &self,
        release: &MobileRelease,
        is_macos: bool,
    ) -> anyhow::Result<MobilePlan> {
        if !self.skip_ios && !is_macos {
            bail!(
                "release mobile needs macOS to build iOS (pass --skip-ios or run `cargo xtask \
                 release android` on {})",
                std::env::consts::OS
            );
        }
        let android = if self.skip_android {
            None
        } else {
            let keystore_properties = self.keystore_properties.clone().context(
                "Android release needs --keystore-properties (or OPENSECOND_ANDROID_KEYSTORE_PROPERTIES)",
            )?;
            Some(
                AndroidArgs {
                    source: self.source.clone(),
                    keystore_properties,
                    google_services: self.google_services.clone(),
                    abis: self.abis.clone(),
                    out_dir: self.out_dir.clone(),
                    notes: self.notes,
                }
                .plan(release)?,
            )
        };
        let ios = if self.skip_ios {
            None
        } else {
            let team_id = self
                .team_id
                .clone()
                .context("iOS release needs --team-id (or APPLE_TEAM_ID)")?;
            Some(
                IosArgs {
                    source: self.source.clone(),
                    team_id,
                    scheme: self.scheme.clone(),
                    configuration: self.configuration.clone(),
                    export_method: self.export_method.clone(),
                    provisioning_profile: self.provisioning_profile.clone(),
                    out_dir: self.out_dir.clone(),
                    notes: self.notes,
                    upload: self.upload,
                    asc_key: self.asc_key.clone(),
                    asc_key_id: self.asc_key_id.clone(),
                    asc_issuer: self.asc_issuer.clone(),
                    apple_id: self.apple_id.clone(),
                    keychain_item: self.keychain_item.clone(),
                }
                .plan(release)?,
            )
        };
        Ok(MobilePlan { android, ios })
    }
}

/// Runs `cargo xtask release mobile`.
///
/// # Errors
///
/// Fails when pre-flight checks, builds, signing, or verification fail.
pub(crate) fn run(args: &MobileArgs) -> anyhow::Result<()> {
    let release = args.source.release()?;
    let plan = args.plan(&release, cfg!(target_os = "macos"))?;
    let workspace = Workspace::discover()?;
    release.check_checkout(workspace.root())?;
    if let Some(android_plan) = &plan.android {
        android::execute(android_plan, &workspace)?;
    }
    if let Some(ios_plan) = &plan.ios {
        ios::execute(ios_plan, &workspace)?;
    }
    Ok(())
}

/// The mobile app directory (`apps/mobile`) under `root`.
#[must_use]
pub(crate) fn mobile_dir(root: &Path) -> PathBuf {
    root.join("apps").join("mobile")
}

/// The release environment variables derived from `release`.
#[must_use]
pub(crate) fn release_env(release: &MobileRelease) -> [(&'static str, String); 2] {
    [
        ("OPENSECOND_VERSION", release.version()),
        ("OPENSECOND_BUILD", release.build().to_string()),
    ]
}

/// The release artifact filename for `platform` (`android` or `ios`) and `ext` (`aab` or `ipa`).
#[must_use]
pub(crate) fn artifact_name(release: &MobileRelease, platform: &str, ext: &str) -> String {
    format!("OpenSecond-{}-{platform}.{ext}", release.artifact_version())
}

/// The default artifact output directory (`target/bundle`).
#[must_use]
pub(crate) fn default_out_dir(workspace: &Workspace) -> PathBuf {
    workspace.target().join("bundle")
}

/// Resolves `path` to an absolute path against the current working directory if relative.
///
/// # Errors
///
/// Fails when the current directory cannot be read.
pub(crate) fn absolutize(path: &Path) -> anyhow::Result<PathBuf> {
    if path.is_absolute() {
        Ok(path.to_path_buf())
    } else {
        Ok(std::env::current_dir()
            .context("reading current directory")?
            .join(path))
    }
}

/// A release artifact written to disk alongside its `.sha256` checksum file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WrittenArtifact {
    /// Path to the copied artifact file.
    pub(crate) path: PathBuf,
    /// Path to the `<name>.sha256` checksum file.
    pub(crate) sha256_path: PathBuf,
    /// Lowercase SHA-256 hex digest.
    pub(crate) sha256: String,
    /// File size in bytes.
    pub(crate) size: u64,
}

/// Copies `src` to `out_dir/name` and writes `out_dir/<name>.sha256`.
///
/// # Errors
///
/// Fails when creating `out_dir`, copying `src`, hashing it, or writing the checksum file fails.
pub(crate) fn write_artifact_and_sha256(
    src: &Path,
    out_dir: &Path,
    name: &str,
) -> anyhow::Result<WrittenArtifact> {
    fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let dest = out_dir.join(name);
    fs::copy(src, &dest)
        .with_context(|| format!("copying {} to {}", src.display(), dest.display()))?;
    let (raw_sha, size) = digest(&dest)?;
    let sha256 = hex(&raw_sha);
    let sha256_path = out_dir.join(format!("{name}.sha256"));
    let line = format!("{sha256}  {name}\n");
    fs::write(&sha256_path, line).with_context(|| format!("writing {}", sha256_path.display()))?;
    Ok(WrittenArtifact {
        path: dest,
        sha256_path,
        sha256,
        size,
    })
}

/// Key-value summary lines printed for a finished mobile artifact.
#[must_use]
pub(crate) fn artifact_summary_lines(
    artifact: &WrittenArtifact,
    release: &MobileRelease,
) -> Vec<String> {
    vec![
        format!("artifact: {}", artifact.path.display()),
        format!(
            "sha256: {} ({})",
            artifact.sha256,
            artifact.sha256_path.display()
        ),
        format!("size: {}", artifact.size),
        format!("version: {}", release.version()),
        format!("build: {}", release.build()),
    ]
}

/// Path to the hand-written release notes for `release` (`docs/releases/<name>.md`).
#[must_use]
pub(crate) fn release_notes_path(root: &Path, release: &MobileRelease) -> PathBuf {
    root.join("docs")
        .join("releases")
        .join(format!("{}.md", release.name()))
}

/// Turns hand-written release markdown into plain store release notes capped at `max_chars`
/// Unicode scalar values without splitting UTF-8 code points.
#[must_use]
pub(crate) fn extract_store_notes(markdown: &str, max_chars: usize) -> String {
    if max_chars == 0 {
        return String::new();
    }
    let plain = plain_notes(markdown);
    if plain.chars().count() <= max_chars {
        return plain;
    }

    let mut out = String::new();
    let mut out_chars = 0usize;
    for line in plain.lines() {
        let line_chars = line.chars().count();
        if out.is_empty() {
            if line_chars <= max_chars {
                out.push_str(line);
                out_chars = line_chars;
                continue;
            }
            if max_chars == 1 {
                if let Some(ch) = line.chars().next() {
                    out.push(ch);
                }
            } else {
                for ch in line.chars().take(max_chars - 1) {
                    out.push(ch);
                }
                out.push('…');
            }
            return out;
        }
        // Account for the joining newline before `line`.
        if out_chars + 1 + line_chars > max_chars {
            break;
        }
        out.push('\n');
        out.push_str(line);
        out_chars += 1 + line_chars;
    }

    while out.ends_with('\n') {
        out.pop();
    }
    if out_chars < max_chars {
        out.push('\n');
    }
    out
}

/// Extracts store release notes from `docs/releases/<name>.md` when present, writes
/// `OpenSecond-<version>-<platform>-notes.txt` into `out_dir`, and prints them when `print_notes`
/// is set.
///
/// # Errors
///
/// Fails when `print_notes` is set and the notes file is missing, or when reading/writing fails.
pub(crate) fn handle_release_notes(
    root: &Path,
    release: &MobileRelease,
    out_dir: &Path,
    platform: &str,
    max_chars: usize,
    print_notes: bool,
) -> anyhow::Result<Option<PathBuf>> {
    let source = release_notes_path(root, release);
    let markdown = match fs::read_to_string(&source) {
        Ok(text) => text,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            ensure!(
                !print_notes,
                "release notes file {} is missing",
                source.display()
            );
            return Ok(None);
        }
        Err(err) => return Err(err).with_context(|| format!("reading {}", source.display())),
    };
    let notes = extract_store_notes(&markdown, max_chars);
    fs::create_dir_all(out_dir).with_context(|| format!("creating {}", out_dir.display()))?;
    let dest = out_dir.join(format!(
        "OpenSecond-{}-{platform}-notes.txt",
        release.artifact_version()
    ));
    fs::write(&dest, &notes).with_context(|| format!("writing {}", dest.display()))?;
    say(&format!(
        "Wrote {platform} release notes to {} ({} chars)",
        dest.display(),
        notes.chars().count()
    ));
    if print_notes {
        super::emit(&[notes]);
    }
    Ok(Some(dest))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use clap::{CommandFactory as _, FromArgMatches as _};

    use super::{
        MobileArgs, PLAY_MAX_NOTES, TESTFLIGHT_MAX_NOTES, artifact_name, artifact_summary_lines,
        extract_store_notes, handle_release_notes, release_env, release_notes_path,
        write_artifact_and_sha256,
    };
    use crate::cli::{Cli, Task};
    use crate::release::mobile_release::{MobileRelease, shared};
    use crate::release::{ReleaseArgs, Step};

    fn tag(name: &str) -> MobileRelease {
        shared(name)
    }

    fn parse(args: &[&str]) -> Result<MobileArgs, clap::Error> {
        let command = Cli::command().mut_subcommand("release", |release| {
            release.mut_subcommand("mobile", |mobile| {
                [
                    "keystore_properties",
                    "google_services",
                    "team_id",
                    "asc_key",
                    "asc_key_id",
                    "asc_issuer",
                    "apple_id",
                    "keychain_item",
                ]
                .into_iter()
                .fold(mobile, |mobile, id| {
                    mobile.mut_arg(id, |arg| arg.env(None::<&str>))
                })
            })
        });
        let matches = command
            .try_get_matches_from(["cargo xtask", "release", "mobile"].iter().chain(args))?;
        match Cli::from_arg_matches(&matches)?.task {
            Task::Release(ReleaseArgs {
                step: Step::Mobile(mobile),
            }) => Ok(*mobile),
            _ => panic!("release mobile"),
        }
    }

    #[test]
    fn release_env_and_artifact_names_match_tag() {
        let rc = tag("v0.1.0-alpha.6");
        assert_eq!(
            release_env(&rc),
            [
                ("OPENSECOND_VERSION", "0.1.0-alpha.6".to_owned()),
                ("OPENSECOND_BUILD", "10006".to_owned()),
            ]
        );
        assert_eq!(
            artifact_name(&rc, "android", "aab"),
            "OpenSecond-0.1.0-alpha.6-android.aab"
        );
        assert_eq!(
            artifact_name(&rc, "ios", "ipa"),
            "OpenSecond-0.1.0-alpha.6-ios.ipa"
        );
        assert_eq!(
            release_notes_path(Path::new("/repo"), &rc),
            Path::new("/repo/docs/releases/v0.1.0-alpha.6.md")
        );
    }

    #[test]
    fn a_build_of_main_carries_its_own_version_and_build() {
        let args = parse(&[
            "--version",
            "0.1.0-alpha.21",
            "--build",
            "10025",
            "--skip-ios",
            "--keystore-properties",
            "/keys/android.properties",
        ])
        .unwrap();
        let release = args.source.release().unwrap();
        let android = args.plan(&release, false).unwrap().android.unwrap();
        assert_eq!(
            release_env(&android.release),
            [
                ("OPENSECOND_VERSION", "0.1.0-alpha.21".to_owned()),
                ("OPENSECOND_BUILD", "10025".to_owned()),
            ]
        );
        assert_eq!(
            artifact_name(&android.release, "android", "aab"),
            "OpenSecond-0.1.0-alpha.21-build.10025-android.aab"
        );
        assert_eq!(
            release_notes_path(Path::new("/repo"), &android.release),
            Path::new("/repo/docs/releases/mobile-v0.1.0-alpha.21.md")
        );
    }

    #[test]
    fn mobile_plan_validates_platforms_and_skip_flags() {
        let rc = tag("v0.1.0-alpha.6");
        let both = parse(&[
            "--tag",
            "v0.1.0-alpha.6",
            "--keystore-properties",
            "/keys/android.properties",
            "--team-id",
            "ABCDE12345",
        ])
        .unwrap();
        let plan = both.plan(&rc, true).unwrap();
        assert!(plan.android.is_some() && plan.ios.is_some());

        let err = both.plan(&rc, false).unwrap_err().to_string();
        assert!(err.contains("needs macOS"), "{err}");

        let android_only = parse(&[
            "--tag",
            "v0.1.0-alpha.6",
            "--skip-ios",
            "--keystore-properties",
            "/keys/android.properties",
        ])
        .unwrap();
        let plan = android_only.plan(&rc, false).unwrap();
        assert!(plan.android.is_some() && plan.ios.is_none());

        let conflict = parse(&["--tag", "v0.1.0-alpha.6", "--skip-android", "--skip-ios"]);
        assert_eq!(
            conflict.unwrap_err().kind(),
            clap::error::ErrorKind::ArgumentConflict
        );

        let missing_keystore = parse(&["--tag", "v0.1.0-alpha.6", "--skip-ios"]).unwrap();
        assert!(
            missing_keystore
                .plan(&rc, false)
                .unwrap_err()
                .to_string()
                .contains("OPENSECOND_ANDROID_KEYSTORE_PROPERTIES")
        );
    }

    #[test]
    fn extract_store_notes_respects_play_and_testflight_caps_including_utf8() {
        let md = "# OpenSecond 0.1.0 alpha 6\n\n## What's new\n- Added streaming turns.\n";
        let short = extract_store_notes(md, PLAY_MAX_NOTES);
        assert_eq!(
            short,
            "OpenSecond 0.1.0 alpha 6\n\nWhat's new\n- Added streaming turns.\n"
        );

        let mut long_lines = String::new();
        for n in 1..=30 {
            std::fmt::Write::write_fmt(
                &mut long_lines,
                format_args!("- Item {n}: multi-byte dash — and detailed release summary.\n"),
            )
            .unwrap();
        }
        let play = extract_store_notes(&long_lines, PLAY_MAX_NOTES);
        assert!(play.chars().count() <= PLAY_MAX_NOTES);
        assert!(play.starts_with("- Item 1:"));

        let single_long_line = "é".repeat(700);
        let capped = extract_store_notes(&single_long_line, PLAY_MAX_NOTES);
        assert_eq!(capped.chars().count(), PLAY_MAX_NOTES);
        assert!(capped.ends_with('…'));

        let testflight = extract_store_notes(&long_lines, TESTFLIGHT_MAX_NOTES);
        assert!(testflight.chars().count() <= TESTFLIGHT_MAX_NOTES);
    }

    #[test]
    fn writes_artifact_and_sha256_and_optional_notes() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("app-release.aab");
        fs::write(&src, b"signed-bundle-bytes").unwrap();
        let out_dir = dir.path().join("bundle");
        let rc = tag("v0.1.0-alpha.6");
        let name = artifact_name(&rc, "android", "aab");
        let written = write_artifact_and_sha256(&src, &out_dir, &name).unwrap();
        assert_eq!(fs::read(&written.path).unwrap(), b"signed-bundle-bytes");
        let sha_file = fs::read_to_string(&written.sha256_path).unwrap();
        assert_eq!(sha_file, format!("{}  {name}\n", written.sha256));
        let summary = artifact_summary_lines(&written, &rc);
        assert!(summary.iter().any(|l| l == "build: 10006"));
        assert!(summary.iter().any(|l| l == "version: 0.1.0-alpha.6"));

        // Missing notes are ignored when `--notes` isn't requested, and error when it is.
        assert_eq!(
            handle_release_notes(dir.path(), &rc, &out_dir, "android", PLAY_MAX_NOTES, false)
                .unwrap(),
            None
        );
        assert!(
            handle_release_notes(dir.path(), &rc, &out_dir, "android", PLAY_MAX_NOTES, true)
                .is_err()
        );

        let notes_dir = dir.path().join("docs/releases");
        fs::create_dir_all(&notes_dir).unwrap();
        fs::write(
            notes_dir.join("v0.1.0-alpha.6.md"),
            "# OpenSecond 0.1.0 alpha 6\n\n- Synced mobile builds.\n",
        )
        .unwrap();
        let notes_file =
            handle_release_notes(dir.path(), &rc, &out_dir, "android", PLAY_MAX_NOTES, false)
                .unwrap()
                .unwrap();
        assert_eq!(
            fs::read_to_string(notes_file).unwrap(),
            "OpenSecond 0.1.0 alpha 6\n\n- Synced mobile builds.\n"
        );
    }
}
