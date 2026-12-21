//! `release mac`: the Mac's part of a release. The Developer ID identity never leaves that Mac's
//! Keychain and no Apple credential is a CI secret (ADR 0032), so the macOS assets are built,
//! signed and notarized here, after CI has built the rest and opened the draft release:
//!
//! 1. the checks: a clean tree at exactly the tag, the tag as on `origin`, the release
//!    workflow's tag run green, and the draft release there;
//! 2. `opensecond-server` (`--profile dist`) built for both `aarch64-apple-darwin` and
//!    `x86_64-apple-darwin`, joined with `lipo` into a universal server binary, signed with the
//!    hardened runtime and a timestamp, notarized (as a zip), and packed into
//!    `opensecond-server-<version>-macos-universal.tar.gz`;
//! 3. `apps/desktop` packaged per architecture (`arm64` and `x64`) with `electron-builder`,
//!    each bundling its architecture-matched `opensecond-server` sidecar and the hosted account's
//!    settings (`release::account`: the environment's, else the repository variables), Developer ID signed,
//!    notarized and stapled, producing `OpenSecond-<version>-macos-arm64.dmg` and
//!    `OpenSecond-<version>-macos-x64.dmg`, and Gatekeeper-verified;
//! 4. both disk images and the universal server archive uploaded to the draft;
//! 5. the runner's and command line's macOS archives that CI put on the draft unsigned, if any,
//!    signed, notarized, repacked as they were and uploaded again (`release::tools`);
//! 6. the workflow's publish stage started, unless `--no-publish`.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context as _, bail, ensure};
use clap::{ArgGroup, Args};

use crate::bundle_macos::app::{SERVER_EXECUTABLE, SERVER_PACKAGE, dmg_name};
use crate::bundle_macos::build::{
    CargoBuild, cargo_build, executable_for, release_rustflags, universal,
};
use crate::bundle_macos::plan::{BuildProfile, BundlePlan, UNIVERSAL_TARGETS};
use crate::bundle_macos::validate::{FlagError, notarization, signing};
use crate::bundle_macos::{self, Layout, dmg, sign, tool};
use crate::cmd;
use crate::files::{remove_dir_if_present, remove_file_if_present};
use crate::release::feed::REPOSITORY;
use crate::release::git::check_tag_checkout;
use crate::release::release_tag;
use crate::release::tag::Tag;
use crate::say;
use crate::workspace::{self, Workspace};

/// The release workflow, as `gh` names it.
pub(crate) const WORKFLOW: &str = "release.yml";
/// The files every server archive holds beside the binary.
const SERVER_EXTRAS: [&str; 3] = ["LICENSE-MIT", "LICENSE-APACHE", "README.md"];

/// Options of `cargo xtask release mac`.
#[derive(Debug, Clone, PartialEq, Eq, Args)]
#[command(group(ArgGroup::new("notary").required(true).args(["keychain_profile", "notary_key"])))]
pub(crate) struct MacArgs {
    /// The release tag, e.g. v0.1.0-alpha.1. The checkout must be exactly at it.
    #[arg(long)]
    pub(crate) tag: String,

    /// The Developer ID Application identity in this Mac's Keychain, as
    /// `security find-identity -v -p codesigning` lists it.
    #[arg(long, value_name = "IDENTITY", env = "OPENSECOND_SIGN_IDENTITY")]
    pub(crate) sign: String,

    /// The notarytool keychain profile with the App Store Connect credentials.
    #[arg(long, value_name = "NAME", env = "OPENSECOND_NOTARY_PROFILE")]
    pub(crate) keychain_profile: Option<String>,

    /// Notarize with this App Store Connect API key (`AuthKey_<id>.p8`), read in place.
    #[arg(
        long,
        value_name = "PATH",
        env = "OPENSECOND_NOTARY_KEY",
        conflicts_with = "keychain_profile",
        requires_all = ["notary_key_id", "notary_issuer"]
    )]
    pub(crate) notary_key: Option<PathBuf>,

    /// The API key's id, with --notary-key.
    #[arg(long, value_name = "ID", env = "OPENSECOND_NOTARY_KEY_ID")]
    pub(crate) notary_key_id: Option<String>,

    /// The API key's issuer id, with --notary-key.
    #[arg(long, value_name = "UUID", env = "OPENSECOND_NOTARY_ISSUER")]
    pub(crate) notary_issuer: Option<String>,

    /// How many compile jobs cargo may run at once (the build runs under `nice`).
    #[arg(
        long,
        short = 'j',
        value_name = "N",
        default_value_t = 4,
        value_parser = clap::value_parser!(u16).range(1..)
    )]
    pub(crate) jobs: u16,

    /// Upload to the draft but don't start the publish stage.
    #[arg(long)]
    pub(crate) no_publish: bool,
}

impl MacArgs {
    /// Validates signing and notarization credentials and builds a [`BundlePlan`].
    ///
    /// # Errors
    ///
    /// Fails when the identity is empty/ad hoc or the notary credentials are incomplete.
    pub(crate) fn plan(&self) -> Result<BundlePlan, FlagError> {
        let sign = signing(Some(&self.sign))?;
        let notary = notarization(
            &sign,
            self.keychain_profile.as_deref(),
            self.notary_key.as_deref(),
            self.notary_key_id.as_deref(),
            self.notary_issuer.as_deref(),
        )?;
        Ok(BundlePlan {
            jobs: self.jobs,
            signing: sign,
            notarization: Some(notary),
        })
    }
}

/// The macOS server archive's name, and the folder inside it.
#[must_use]
pub(crate) fn server_archive(version: &str) -> (String, String) {
    let dir = format!("opensecond-server-{version}-macos-universal");
    (format!("{dir}.tar.gz"), dir)
}

/// The title `release.yml`'s `run-name` gives the build stage's run of `tag`.
#[must_use]
pub(crate) fn build_run_title(tag: &str) -> String {
    format!("Release {tag} (build)")
}

/// Whether `gh run list --json headBranch,displayTitle,status,conclusion` output has a
/// successful build-stage run of the release workflow for `tag`.
#[must_use]
pub(crate) fn tag_run_succeeded(runs_json: &str, tag: &str) -> bool {
    let Ok(serde_json::Value::Array(runs)) = serde_json::from_str(runs_json) else {
        return false;
    };
    let title = build_run_title(tag);
    runs.iter().any(|run| {
        run["headBranch"] == tag
            && run["displayTitle"] == title.as_str()
            && run["status"] == "completed"
            && run["conclusion"] == "success"
    })
}

/// What's wrong with the release `gh release view --json tagName,isDraft,isPrerelease` shows
/// for `tag`, if anything.
#[must_use]
pub(crate) fn draft_problem(release_json: &str, tag: &Tag) -> Option<String> {
    let Ok(release) = serde_json::from_str::<serde_json::Value>(release_json) else {
        return Some("gh's answer about the release doesn't read".to_owned());
    };
    let name = tag.name();
    if release["tagName"] != name.as_str() {
        return Some(format!("the release isn't {name}'s"));
    }
    if release["isDraft"] != true {
        return Some(format!(
            "{name}'s release is published already; a published release isn't changed"
        ));
    }
    if release["isPrerelease"] != tag.prerelease() {
        return Some(format!(
            "{name}'s draft should be marked {}",
            if tag.prerelease() {
                "a pre-release"
            } else {
                "a full release"
            }
        ));
    }
    None
}

/// A `gh` command on the repository.
fn gh(args: &[&str]) -> Command {
    let mut command = Command::new("gh");
    command.args(args).args(["--repo", REPOSITORY]);
    command
}

/// The `gh run list` command for the release workflow's runs of `commit`.
#[must_use]
pub(crate) fn run_list_command(commit: &str) -> Command {
    gh(&[
        "run",
        "list",
        "--workflow",
        WORKFLOW,
        "--commit",
        commit,
        "--json",
        "headBranch,displayTitle,status,conclusion,url",
        "--limit",
        "50",
    ])
}

/// The `gh release view` command for `tag`.
#[must_use]
pub(crate) fn release_view_command(tag: &Tag) -> Command {
    gh(&[
        "release",
        "view",
        &tag.name(),
        "--json",
        "tagName,isDraft,isPrerelease",
    ])
}

/// The `gh release upload --clobber` command for `files`.
#[must_use]
pub(crate) fn upload_command(tag: &Tag, files: &[PathBuf]) -> Command {
    let mut command = Command::new("gh");
    command
        .args(["release", "upload", &tag.name()])
        .args(files)
        .args(["--clobber", "--repo", REPOSITORY]);
    command
}

/// The `gh workflow run` command that starts the publish stage of `tag`, on the tag's ref so the
/// tag-only `release` environment admits it.
#[must_use]
pub(crate) fn publish_command(tag: &Tag) -> Command {
    let name = tag.name();
    gh(&[
        "workflow",
        "run",
        WORKFLOW,
        "--ref",
        &name,
        "-f",
        &format!("tag={name}"),
        "-f",
        "stage=publish",
    ])
}

/// The `cargo build` command that compiles `opensecond-server` (`--profile dist`) for both macOS
/// architectures with `--remap-path-prefix` release paths.
#[must_use]
pub(crate) fn server_build_command(
    cargo: OsString,
    jobs: u16,
    layout: &Layout,
    tag: &Tag,
) -> Command {
    let mut command = cargo_build(
        cargo,
        &CargoBuild {
            packages: &[SERVER_PACKAGE],
            profile: BuildProfile::Dist,
            jobs,
            feature: None,
            targets: &UNIVERSAL_TARGETS,
        },
        layout.root(),
        layout.target(),
    );
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let cargo_home = std::env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|home| home.join(".cargo")));
    let flags = release_rustflags(
        std::env::var("RUSTFLAGS").ok().as_deref(),
        home.as_deref(),
        cargo_home.as_deref(),
        layout.root(),
    );
    command
        .env("OPENSECOND_VERSION", tag.version())
        .env("OPENSECOND_BUILD", tag.build().to_string())
        .env("RUSTFLAGS", flags);
    command
}

/// The staged, signed `opensecond-server` sidecar path for `arch` (`arm64` or `x64`), kept under
/// `Layout::server_dir` so signing does not mutate Cargo's `target/` output in place.
#[must_use]
pub(crate) fn sidecar_path(layout: &Layout, arch: &str) -> PathBuf {
    layout
        .server_dir()
        .join(format!("sidecar-{arch}"))
        .join(SERVER_EXECUTABLE)
}

/// Strips the `"Developer ID Application:"` prefix from a macOS code-signing identity so
/// `electron-builder` accepts it in `CSC_NAME`, while leaving already-stripped names and
/// certificate SHA-1 hashes intact.
#[must_use]
pub(crate) fn electron_csc_name(identity: &str) -> &str {
    let trimmed = identity.trim();
    trimmed
        .strip_prefix("Developer ID Application:")
        .map_or(trimmed, str::trim)
}

/// The `pnpm` command that packages and Developer ID signs the Electron app for `arch` (`arm64`
/// or `x64`), staging `server_bin` inside the `.app` bundle and baking in the `account` settings.
#[must_use]
pub(crate) fn electron_pack_command(
    root: &Path,
    tag: &Tag,
    arch: &str,
    signing_identity: &str,
    server_bin: &Path,
    account: &[(&str, String)],
) -> Command {
    let script = if arch == "arm64" {
        "pack:mac:arm64"
    } else {
        "pack:mac:x64"
    };
    let mut command = Command::new("pnpm");
    command
        .args(["--filter", "@opensecond/desktop", "run", script])
        .arg(format!("-c.extraMetadata.version={}", tag.version()))
        .arg(format!("-c.extraMetadata.opensecondBuild={}", tag.build()))
        .current_dir(root)
        .env("OPENSECOND_SERVER_BIN", server_bin)
        .env("CSC_NAME", electron_csc_name(signing_identity))
        .env("OPENSECOND_VERSION", tag.version())
        .env("OPENSECOND_BUILD", tag.build().to_string())
        .envs(account.iter().map(|(name, value)| (name, value)));
    command
}

/// Runs `release mac`.
///
/// # Errors
///
/// Fails when a check fails or any build, signing, notarization, or upload step fails.
pub(crate) fn run(args: &MacArgs) -> anyhow::Result<()> {
    bundle_macos::require_macos("release mac")?;
    let tag = release_tag(&args.tag)?;
    let plan = args.plan()?;
    let notarization = plan
        .notarization
        .as_ref()
        .context("release mac requires notarization credentials")?;
    let layout = Layout::new(Workspace::discover()?);
    check(&tag, layout.root())?;
    let account = super::account::desktop()?;

    say("Building opensecond-server (--profile dist) for arm64 and x86_64");
    let messages = cmd::stdout(&mut server_build_command(
        workspace::cargo(),
        plan.jobs,
        &layout,
        &tag,
    ))?;
    let server_arm64 = executable_for(&messages, SERVER_EXECUTABLE, "aarch64-apple-darwin")
        .context("cargo built opensecond-server but named no aarch64-apple-darwin binary")?;
    let server_x64 = executable_for(&messages, SERVER_EXECUTABLE, "x86_64-apple-darwin")
        .context("cargo built opensecond-server but named no x86_64-apple-darwin binary")?;
    let universal_server = universal(&messages, SERVER_EXECUTABLE, &layout.universal_dir("dist"))?;
    let server_archive = package_server(&plan, &layout, &universal_server, &tag)?;

    say("Preparing desktop workspace dependencies and Electron binary");
    cmd::run(
        Command::new("pnpm")
            .args(["install", "--frozen-lockfile"])
            .current_dir(layout.root()),
    )?;
    cmd::run(
        Command::new("pnpm")
            .args(["--filter", "@opensecond/desktop", "run", "electron:install"])
            .current_dir(layout.root()),
    )?;

    let release_dir = layout.root().join("apps/desktop/release");
    let mut dmgs = Vec::with_capacity(2);
    for (arch, server_bin) in [("arm64", &server_arm64), ("x64", &server_x64)] {
        say(&format!("Packaging signed Electron DMG for macOS {arch}"));
        let staged_server = stage_signed_sidecar(&plan, &layout, arch, server_bin)?;
        cmd::run(&mut electron_pack_command(
            layout.root(),
            &tag,
            arch,
            plan.signing.codesign_identity(),
            &staged_server,
            &account,
        ))?;
        let dmg_path = release_dir.join(dmg_name(&tag.version(), arch));
        ensure!(
            dmg_path.is_file(),
            "expected packaged disk image at {}",
            dmg_path.display()
        );
        sign::sign_dmg(&plan.signing, &dmg_path)?;
        sign::notarize_file(&dmg_path, notarization, &layout.notary_log())?;
        sign::staple(&dmg_path)?;
        if dmg::gui_session() {
            cmd::run(&mut dmg::spctl_open_command(&dmg_path))?;
            say(&format!("Gatekeeper accepts {}", dmg_path.display()));
        } else {
            say("Skipped Gatekeeper check (spctl): no logged-in desktop session");
        }
        dmgs.push(dmg_path);
    }

    let mut uploads = dmgs;
    uploads.push(server_archive);
    say(&format!("Uploading to the draft release {}", tag.name()));
    cmd::run(&mut upload_command(&tag, &uploads))?;
    super::tools::sign_tools(&plan, &layout, &tag)?;
    if args.no_publish {
        say(&format!(
            "Uploaded; start the publish stage with `{}`",
            cmd::describe(&publish_command(&tag))
        ));
    } else {
        cmd::run(&mut publish_command(&tag))?;
        say(&format!(
            "Started the publish stage of {}; follow it with `gh run list --workflow {WORKFLOW}`",
            tag.name()
        ));
    }
    Ok(())
}

/// The checks before anything is built.
fn check(tag: &Tag, root: &Path) -> anyhow::Result<()> {
    let name = tag.name();
    let commit = check_tag_checkout(&tag.name(), root)?;
    let runs = cmd::stdout(&mut run_list_command(&commit))?;
    ensure!(
        tag_run_succeeded(&runs, &name),
        "the release workflow's build run for {name} (\"{}\") hasn't succeeded (yet); see \
         `gh run list --workflow {WORKFLOW}`",
        build_run_title(&name)
    );
    let release = cmd::stdout(&mut release_view_command(tag))
        .with_context(|| format!("there's no release for {name}; the tag run makes the draft"))?;
    if let Some(problem) = draft_problem(&release, tag) {
        bail!(problem);
    }
    say(&format!(
        "{name} is clean, on origin, built by CI, and its draft is waiting"
    ));
    Ok(())
}

/// Signs, notarizes and packs the universal server `binary` as the release's macOS server
/// archive; returns its path.
fn package_server(
    plan: &BundlePlan,
    layout: &Layout,
    binary: &Path,
    tag: &Tag,
) -> anyhow::Result<PathBuf> {
    let (archive_name, dir_name) = server_archive(&tag.version());
    let work = layout.server_dir();
    remove_dir_if_present(&work)?;
    let dir = work.join(&dir_name);
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let server = dir.join(SERVER_EXECUTABLE);
    fs::copy(binary, &server)
        .with_context(|| format!("copying {} to {}", binary.display(), server.display()))?;
    for extra in SERVER_EXTRAS {
        let from = layout.root().join(extra);
        fs::copy(&from, dir.join(extra)).with_context(|| format!("copying {}", from.display()))?;
    }
    sign::sign(&plan.signing, &server, sign::Seal::default())?;
    if let Some(notarization) = &plan.notarization {
        let upload = work.join("server-notary-upload.zip");
        sign::zip_bundle(&server, &upload)?;
        let verdict = sign::notarize_file(&upload, notarization, &layout.notary_log());
        remove_file_if_present(&upload)?;
        verdict?;
        say("Notarized the server (a bare binary can't be stapled; Gatekeeper checks it online)");
    }
    let archive = layout.out_dir().join(&archive_name);
    remove_file_if_present(&archive)?;
    cmd::run(
        Command::new(tool::TAR)
            .env("COPYFILE_DISABLE", "1")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(&work)
            .arg(&dir_name),
    )?;
    say(&format!("Packed {}", archive.display()));
    Ok(archive)
}

/// Stages a clean copy of `server_bin` for `arch` under `Layout::server_dir` and signs it with
/// the hardened runtime so `electron-builder` bundles a signed sidecar without mutating `target/`.
fn stage_signed_sidecar(
    plan: &BundlePlan,
    layout: &Layout,
    arch: &str,
    server_bin: &Path,
) -> anyhow::Result<PathBuf> {
    let staged = sidecar_path(layout, arch);
    let dir = staged
        .parent()
        .context("staged sidecar path has no parent directory")?;
    remove_dir_if_present(dir)?;
    fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    fs::copy(server_bin, &staged)
        .with_context(|| format!("copying {} to {}", server_bin.display(), staged.display()))?;
    sign::sign(&plan.signing, &staged, sign::Seal::default())?;
    Ok(staged)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::Path;
    use std::process::Command;

    use clap::{CommandFactory as _, FromArgMatches as _};

    use super::{
        MacArgs, draft_problem, electron_csc_name, electron_pack_command, publish_command,
        run_list_command, server_archive, server_build_command, sidecar_path, tag_run_succeeded,
        upload_command,
    };
    use crate::bundle_macos::Layout;
    use crate::bundle_macos::plan::{Notarization, Signing};
    use crate::cli::{Cli, Task};
    use crate::cmd::describe;
    use crate::release::tag::Tag;
    use crate::release::{ReleaseArgs, Step};
    use crate::workspace::Workspace;

    fn tag(name: &str) -> Tag {
        Tag::parse(name).unwrap()
    }

    fn parse(args: &[&str]) -> Result<MacArgs, clap::Error> {
        let command = Cli::command().mut_subcommand("release", |release| {
            release.mut_subcommand("mac", |mac| {
                [
                    "sign",
                    "keychain_profile",
                    "notary_key",
                    "notary_key_id",
                    "notary_issuer",
                ]
                .into_iter()
                .fold(mac, |mac, id| mac.mut_arg(id, |arg| arg.env(None::<&str>)))
            })
        });
        let matches =
            command.try_get_matches_from(["cargo xtask", "release", "mac"].iter().chain(args))?;
        match Cli::from_arg_matches(&matches)?.task {
            Task::Release(ReleaseArgs {
                step: Step::Mac(mac),
            }) => Ok(mac),
            _ => panic!("release mac"),
        }
    }

    #[test]
    fn the_mac_leg_plans_signing_and_notarization() {
        let args = parse(&[
            "--tag",
            "v0.1.0-alpha.1",
            "--sign",
            "Developer ID Application: Example (ABCDE12345)",
            "--keychain-profile",
            "opensecond-notary",
        ])
        .unwrap();
        assert_eq!(args.jobs, 4);
        assert!(!args.no_publish);
        let plan = args.plan().unwrap();
        assert_eq!(
            plan.signing,
            Signing::Identity("Developer ID Application: Example (ABCDE12345)".into())
        );
        assert_eq!(
            plan.notarization,
            Some(Notarization::Profile {
                keychain_profile: "opensecond-notary".into()
            })
        );
    }

    #[test]
    fn the_mac_leg_needs_an_identity_and_notary_credentials() {
        let err = parse(&["--tag", "v0.1.0", "--keychain-profile", "p"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        let err = parse(&["--tag", "v0.1.0", "--sign", "Example"]).unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::MissingRequiredArgument);
        let args = parse(&[
            "--tag",
            "v0.1.0",
            "--sign",
            "-",
            "--notary-key",
            "/keys/AuthKey_ABC123.p8",
            "--notary-key-id",
            "ABC123",
            "--notary-issuer",
            "issuer",
            "--no-publish",
            "-j",
            "2",
        ])
        .unwrap();
        assert!(args.no_publish);
        assert!(
            args.plan().is_err(),
            "an ad hoc signature can't be notarized"
        );
    }

    #[test]
    fn server_build_and_electron_pack_commands_pass_version_and_sidecar() {
        let layout = Layout::new(Workspace::new("/work/opensecond".into(), "/work/t".into()));
        let t = tag("v0.1.0-alpha.1");
        let build = server_build_command("cargo".into(), 4, &layout, &t);
        assert!(describe(&build).contains("--package opensecond-server --profile dist"));
        assert!(
            describe(&build).contains("--target aarch64-apple-darwin --target x86_64-apple-darwin")
        );

        let pack = electron_pack_command(
            layout.root(),
            &t,
            "arm64",
            "Developer ID Application: Example",
            Path::new("/work/t/aarch64-apple-darwin/dist/opensecond-server"),
            &[
                (
                    "OPENSECOND_ACCOUNT_ISSUER",
                    "https://auth.example.com".to_owned(),
                ),
                ("OPENSECOND_ACCOUNT_CLIENT_ID", "example-client".to_owned()),
            ],
        );
        assert_eq!(
            describe(&pack),
            "pnpm --filter @opensecond/desktop run pack:mac:arm64 \
             -c.extraMetadata.version=0.1.0-alpha.1 -c.extraMetadata.opensecondBuild=10001"
        );
        assert_eq!(env_value(&pack, "CSC_NAME"), Some("Example"));
        assert_eq!(
            env_value(&pack, "OPENSECOND_ACCOUNT_ISSUER"),
            Some("https://auth.example.com")
        );
        assert_eq!(
            env_value(&pack, "OPENSECOND_ACCOUNT_CLIENT_ID"),
            Some("example-client")
        );
    }

    fn env_value<'a>(command: &'a Command, name: &str) -> Option<&'a str> {
        command
            .get_envs()
            .find(|(key, _)| *key == name)
            .and_then(|(_, value)| value)
            .and_then(OsStr::to_str)
    }

    #[test]
    fn electron_csc_name_strips_developer_id_application_prefix() {
        assert_eq!(
            electron_csc_name("Developer ID Application: Example (TEAM)"),
            "Example (TEAM)"
        );
        assert_eq!(
            electron_csc_name("  Developer ID Application:  Example (TEAM)  "),
            "Example (TEAM)"
        );
        assert_eq!(electron_csc_name("Example (TEAM)"), "Example (TEAM)");
        assert_eq!(electron_csc_name("  Example (TEAM)  "), "Example (TEAM)");
        assert_eq!(
            electron_csc_name("0123456789ABCDEF0123456789ABCDEF01234567"),
            "0123456789ABCDEF0123456789ABCDEF01234567"
        );
        assert_eq!(
            electron_csc_name("developer id application: Example (TEAM)"),
            "developer id application: Example (TEAM)"
        );
    }

    #[test]
    fn electron_pack_command_sets_stripped_csc_name_env() {
        let layout = Layout::new(Workspace::new("/work/opensecond".into(), "/work/t".into()));
        let t = tag("v0.1.0-alpha.1");
        let server_bin = Path::new("/work/t/aarch64-apple-darwin/dist/opensecond-server");

        let with_prefix = electron_pack_command(
            layout.root(),
            &t,
            "arm64",
            "Developer ID Application: Example (TEAM)",
            server_bin,
            &[],
        );
        assert_eq!(env_value(&with_prefix, "CSC_NAME"), Some("Example (TEAM)"));

        let stripped =
            electron_pack_command(layout.root(), &t, "x64", "Example (TEAM)", server_bin, &[]);
        assert_eq!(env_value(&stripped, "CSC_NAME"), Some("Example (TEAM)"));

        let sha1 = electron_pack_command(
            layout.root(),
            &t,
            "arm64",
            "0123456789ABCDEF0123456789ABCDEF01234567",
            server_bin,
            &[],
        );
        assert_eq!(
            env_value(&sha1, "CSC_NAME"),
            Some("0123456789ABCDEF0123456789ABCDEF01234567")
        );
    }

    #[test]
    fn sidecar_path_stages_each_arch_under_server_dir() {
        let layout = Layout::new(Workspace::new("/work/opensecond".into(), "/work/t".into()));
        let arm64 = sidecar_path(&layout, "arm64");
        let x64 = sidecar_path(&layout, "x64");

        assert_eq!(
            arm64,
            layout
                .server_dir()
                .join("sidecar-arm64")
                .join("opensecond-server")
        );
        assert_eq!(
            x64,
            layout
                .server_dir()
                .join("sidecar-x64")
                .join("opensecond-server")
        );
        assert_ne!(arm64, x64);
        assert!(x64.starts_with(layout.server_dir()));

        let pack = electron_pack_command(
            layout.root(),
            &tag("v0.1.0-alpha.1"),
            "x64",
            "Developer ID Application: Example (TEAM)",
            &x64,
            &[],
        );
        assert_eq!(env_value(&pack, "OPENSECOND_SERVER_BIN"), x64.to_str());
    }

    #[test]
    fn the_server_archive_is_named_for_the_version() {
        assert_eq!(
            server_archive("0.1.0-alpha.1"),
            (
                "opensecond-server-0.1.0-alpha.1-macos-universal.tar.gz".to_owned(),
                "opensecond-server-0.1.0-alpha.1-macos-universal".to_owned()
            )
        );
    }

    #[test]
    fn only_a_green_build_run_of_the_tag_counts() {
        let runs = r#"[
            {"headBranch":"v0.1.0-alpha.1","displayTitle":"Release v0.1.0-alpha.1 (publish)","status":"completed","conclusion":"success"},
            {"headBranch":"v0.1.0-alpha.1","displayTitle":"Release v0.1.0-alpha.1 (build)","status":"completed","conclusion":"failure"},
            {"headBranch":"v0.1.0-alpha.1","displayTitle":"Release v0.1.0-alpha.1 (build)","status":"in_progress","conclusion":""},
            {"headBranch":"main","displayTitle":"Release v0.1.0-alpha.1 (build)","status":"completed","conclusion":"success"}
        ]"#;
        assert!(!tag_run_succeeded(runs, "v0.1.0-alpha.1"));
        let green = r#"[{"headBranch":"v0.1.0-alpha.1","displayTitle":"Release v0.1.0-alpha.1 (build)","status":"completed","conclusion":"success"}]"#;
        assert!(tag_run_succeeded(green, "v0.1.0-alpha.1"));
        assert!(!tag_run_succeeded(green, "v0.1.0"));
        assert!(!tag_run_succeeded("not json", "v0.1.0"));
    }

    #[test]
    fn the_release_must_be_a_draft_of_the_right_kind() {
        let rc = tag("v0.1.0-alpha.1");
        let draft = r#"{"tagName":"v0.1.0-alpha.1","isDraft":true,"isPrerelease":true}"#;
        assert_eq!(draft_problem(draft, &rc), None);
        let published = r#"{"tagName":"v0.1.0-alpha.1","isDraft":false,"isPrerelease":true}"#;
        assert!(
            draft_problem(published, &rc)
                .unwrap()
                .contains("published already")
        );
        let full = r#"{"tagName":"v0.1.0-alpha.1","isDraft":true,"isPrerelease":false}"#;
        assert!(draft_problem(full, &rc).unwrap().contains("a pre-release"));
        assert!(draft_problem(draft, &tag("v0.1.0")).is_some());
        assert!(draft_problem("", &rc).is_some());
    }

    #[test]
    fn the_gh_commands_name_the_repository_and_the_tag() {
        let rc = tag("v0.1.0-alpha.1");
        assert_eq!(
            describe(&run_list_command("abc123")),
            "gh run list --workflow release.yml --commit abc123 --json \
             headBranch,displayTitle,status,conclusion,url --limit 50 --repo opensecond/opensecond"
        );
        assert_eq!(
            describe(&upload_command(&rc, &["a.dmg".into(), "b.tar.gz".into()])),
            "gh release upload v0.1.0-alpha.1 a.dmg b.tar.gz --clobber --repo opensecond/opensecond"
        );
        assert_eq!(
            describe(&publish_command(&rc)),
            "gh workflow run release.yml --ref v0.1.0-alpha.1 -f tag=v0.1.0-alpha.1 -f stage=publish \
             --repo opensecond/opensecond"
        );
    }
}
