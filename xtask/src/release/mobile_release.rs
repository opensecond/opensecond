//! What a phone build is released as: a shared release tag (`v0.1.0-alpha.20`, every platform
//! from one tag), a mobile tag of its own (`mobile-v0.1.0-alpha.21`), or a commit of `main` with
//! an explicit version and, where needed, build number.
//!
//! The stores take a build only when its number (`CFBundleVersion`, `versionCode`) is above every
//! one they have. So a phone build's number must be above that of every release tag its commit
//! already contains, shared or mobile.

use std::path::Path;

use anyhow::{Context as _, ensure};
use clap::Args;

use crate::release::git::{check_clean, check_on_main, check_tag_checkout, contained_tags};
use crate::release::release_tag;
use crate::release::tag::Tag;
use crate::say;

/// What a mobile tag has before its `vX.Y.Z…`. The release workflow runs on `v*` tags only, so a
/// mobile tag starts no server or desktop release.
pub(crate) const MOBILE_TAG_PREFIX: &str = "mobile-";
/// Google Play's highest `versionCode`; iOS builds keep to it too, so both stay in step.
pub(crate) const MAX_BUILD: u64 = 2_100_000_000;

/// Which commit to build, and the numbers to give it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Args)]
pub(crate) struct ReleaseSource {
    /// The release tag, shared with the server and desktop (v0.1.0-alpha.6) or the phones' own
    /// (mobile-v0.1.0-alpha.7). The checkout must be exactly at it.
    #[arg(long, required_unless_present = "version", conflicts_with = "version")]
    pub(crate) tag: Option<String>,

    /// Build the checked-out commit of main without a tag, as this version (0.1.0-alpha.7).
    #[arg(long, value_name = "VERSION")]
    pub(crate) version: Option<String>,

    /// The build number (iOS `CFBundleVersion`, Android `versionCode`), instead of the one the
    /// version gives. It must be above every release this commit contains.
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..=MAX_BUILD))]
    pub(crate) build: Option<u64>,
}

impl ReleaseSource {
    /// The release these options name.
    ///
    /// # Errors
    ///
    /// Fails when the tag or version is malformed, or a shared tag isn't of the workspace's
    /// version.
    pub(crate) fn release(&self) -> anyhow::Result<MobileRelease> {
        let (version, origin) = match (&self.tag, &self.version) {
            (Some(tag), None) => match tag.strip_prefix(MOBILE_TAG_PREFIX) {
                Some(rest) => {
                    let version = Tag::parse(rest)
                        .with_context(|| format!("`{tag}` is not a mobile release tag"))?;
                    (version, Origin::MobileTag)
                }
                None => (release_tag(tag)?, Origin::SharedTag),
            },
            (None, Some(version)) => {
                let parsed = Tag::parse(&format!("v{version}")).with_context(|| {
                    format!("--version {version} is not a release version (e.g. 0.1.0-alpha.7)")
                })?;
                (parsed, Origin::Main)
            }
            _ => anyhow::bail!("pass either --tag or --version"),
        };
        Ok(MobileRelease {
            version,
            origin,
            build: self.build,
        })
    }
}

/// Where a phone build is cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    /// A tag every platform is released from.
    SharedTag,
    /// A tag of the phones' own.
    MobileTag,
    /// A commit of `main` without a tag.
    Main,
}

/// A phone release: its version, its build number and where it is cut from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MobileRelease {
    version: Tag,
    origin: Origin,
    /// The build number given, when the version's own isn't used.
    build: Option<u64>,
}

impl MobileRelease {
    /// The full version (`OPENSECOND_VERSION`, `OpenSecondVersion`): `0.1.0-alpha.7`.
    #[must_use]
    pub(crate) fn version(&self) -> String {
        self.version.version()
    }

    /// The version the stores show, `0.1.0`.
    #[must_use]
    pub(crate) fn base(&self) -> String {
        self.version.base()
    }

    /// The build number: the one given, else the version's.
    #[must_use]
    pub(crate) fn build(&self) -> u64 {
        self.build.unwrap_or_else(|| self.version.build())
    }

    /// Its tag; for a commit of `main`, the mobile tag its version would have. Its release notes
    /// are in `docs/releases/<name>.md`.
    #[must_use]
    pub(crate) fn name(&self) -> String {
        match self.origin {
            Origin::SharedTag => self.version.name(),
            Origin::MobileTag | Origin::Main => {
                format!("{MOBILE_TAG_PREFIX}{}", self.version.name())
            }
        }
    }

    /// Its artifacts' version: with the build number when that isn't the version's own, so two
    /// builds of one version don't overwrite each other.
    #[must_use]
    pub(crate) fn artifact_version(&self) -> String {
        if self.build() == self.version.build() {
            self.version()
        } else {
            format!("{}-build.{}", self.version(), self.build())
        }
    }

    /// Checks the checkout at `root`: clean, at the tag (the same commit as on `origin`), for the
    /// phones' own releases a commit of `main`, and with a build number the stores will take.
    ///
    /// # Errors
    ///
    /// Fails when any of that isn't so.
    pub(crate) fn check_checkout(&self, root: &Path) -> anyhow::Result<()> {
        match self.origin {
            Origin::SharedTag => {
                check_tag_checkout(&self.name(), root)?;
            }
            Origin::MobileTag => {
                check_tag_checkout(&self.name(), root)?;
                check_on_main(root)?;
            }
            Origin::Main => {
                check_clean("main", root)?;
                check_on_main(root)?;
            }
        }
        let tags = contained_tags(root)?;
        match self.check_build(tags.lines()) {
            // A shared tag's own number stays usable for rebuilding it, whatever else is tagged.
            Err(problem) if self.origin == Origin::SharedTag && self.build.is_none() => {
                say(&format!("Warning: {problem:#}"));
                Ok(())
            }
            checked => checked,
        }
    }

    /// Checks that the build number is above that of every release tag in `contained` (the tags
    /// in this commit's history; what isn't a release tag is skipped) but its own.
    ///
    /// # Errors
    ///
    /// Fails, naming the tag, when one of them has this number or a higher one.
    pub(crate) fn check_build<'a>(
        &self,
        contained: impl IntoIterator<Item = &'a str>,
    ) -> anyhow::Result<()> {
        let own = (self.origin != Origin::Main).then(|| self.name());
        let newest = contained
            .into_iter()
            .map(str::trim)
            .filter(|name| Some(*name) != own.as_deref())
            .filter_map(|name| {
                let tag = Tag::parse(name.strip_prefix(MOBILE_TAG_PREFIX).unwrap_or(name)).ok()?;
                Some((tag.build(), name))
            })
            .max();
        if let Some((build, name)) = newest {
            ensure!(
                self.build() > build,
                "build {} isn't above {name}'s ({build}), which this commit contains, and the \
                 stores only take a higher number: use a later version, or --build {} or more",
                self.build(),
                build + 1
            );
        }
        Ok(())
    }
}

/// The release of a shared tag, for tests.
#[cfg(test)]
pub(crate) fn shared(tag: &str) -> MobileRelease {
    MobileRelease {
        version: Tag::parse(tag).unwrap(),
        origin: Origin::SharedTag,
        build: None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::Command;

    use clap::{CommandFactory as _, Parser};

    use super::{MAX_BUILD, MobileRelease, ReleaseSource};
    use crate::release::{WORKSPACE_VERSION, release_tag};

    #[derive(Debug, Parser)]
    struct Options {
        #[command(flatten)]
        source: ReleaseSource,
    }

    fn parse(args: &[&str]) -> Result<ReleaseSource, clap::Error> {
        Options::try_parse_from(["test"].iter().chain(args)).map(|options| options.source)
    }

    fn release(args: &[&str]) -> MobileRelease {
        parse(args).unwrap().release().unwrap()
    }

    #[test]
    fn a_shared_tag_gives_the_numbers_every_platform_has() {
        let tag = format!("v{WORKSPACE_VERSION}-alpha.20");
        let shared = release(&["--tag", &tag]);
        let everyones = release_tag(&tag).unwrap();
        assert_eq!(shared.name(), tag);
        assert_eq!(shared.version(), everyones.version());
        assert_eq!(shared.build(), everyones.build());
        assert_eq!(shared.artifact_version(), everyones.version());
        // It releases the workspace, so it has the workspace's version.
        let other = parse(&["--tag", "v99.0.0"]).unwrap().release();
        assert!(
            other
                .unwrap_err()
                .to_string()
                .contains("workspace's version")
        );
    }

    #[test]
    fn a_mobile_tag_has_a_version_of_its_own() {
        let mobile = release(&["--tag", "mobile-v7.2.3-beta.4"]);
        assert_eq!(mobile.name(), "mobile-v7.2.3-beta.4");
        assert_eq!(mobile.version(), "7.2.3-beta.4");
        assert_eq!(mobile.base(), "7.2.3");
        assert_eq!(mobile.build(), 7_020_336);
        for bad in [
            "mobile-7.2.3",
            "mobile-v7.2",
            "mobile-v7.2.3-alpha.33",
            "mobile-mobile-v7.2.3",
            "ios-v7.2.3",
        ] {
            assert!(parse(&["--tag", bad]).unwrap().release().is_err(), "{bad}");
        }
        // It is no release of the server and desktop.
        assert!(release_tag("mobile-v0.1.0-alpha.1").is_err());
    }

    #[test]
    fn main_is_built_as_the_version_and_build_given() {
        let main = release(&["--version", "0.1.0-alpha.21"]);
        assert_eq!(
            (main.version().as_str(), main.build()),
            ("0.1.0-alpha.21", 10_021)
        );
        assert_eq!(main.name(), "mobile-v0.1.0-alpha.21");
        assert_eq!(main.artifact_version(), "0.1.0-alpha.21");

        let again = release(&["--version", "0.1.0-alpha.21", "--build", "10025"]);
        assert_eq!(
            (again.version().as_str(), again.build()),
            ("0.1.0-alpha.21", 10_025)
        );
        assert_eq!(again.artifact_version(), "0.1.0-alpha.21-build.10025");
        let bad = parse(&["--version", "v0.1.0-alpha.21"]).unwrap().release();
        assert!(bad.is_err());
    }

    #[test]
    fn it_takes_a_tag_or_a_version_and_a_build_the_stores_can_hold() {
        use clap::error::ErrorKind;
        Options::command().debug_assert();
        let kind = |args: &[&str]| parse(args).unwrap_err().kind();
        assert_eq!(kind(&[]), ErrorKind::MissingRequiredArgument);
        assert_eq!(kind(&["--build", "7"]), ErrorKind::MissingRequiredArgument);
        assert_eq!(
            kind(&["--tag", "v0.1.0", "--version", "0.1.0"]),
            ErrorKind::ArgumentConflict
        );
        let over = (MAX_BUILD + 1).to_string();
        for bad in ["0", "1.5", "x", over.as_str()] {
            assert_eq!(
                kind(&["--version", "0.1.0", "--build", bad]),
                ErrorKind::ValueValidation,
                "{bad}"
            );
        }
        let most = MAX_BUILD.to_string();
        assert_eq!(
            release(&["--version", "0.1.0", "--build", &most]).build(),
            MAX_BUILD
        );
    }

    #[test]
    fn the_build_is_above_every_release_the_commit_contains() {
        let tags = ["v0.1.0-alpha.20", "mobile-v0.1.0-alpha.22", "latest", ""];
        let mobile = release(&["--tag", "mobile-v0.1.0-alpha.23"]);
        assert!(mobile.check_build(tags).is_ok());
        assert!(mobile.check_build([]).is_ok());
        // Its own tag doesn't count against it.
        let latest = release(&["--tag", "mobile-v0.1.0-alpha.22"]);
        assert!(latest.check_build(tags).is_ok());
        // The same number under the other kind of tag does, and so does a higher one.
        for taken in ["mobile-v0.1.0-alpha.20", "mobile-v0.1.0-alpha.21"] {
            let problem = release(&["--tag", taken]).check_build(tags).unwrap_err();
            let problem = problem.to_string();
            assert!(problem.contains("mobile-v0.1.0-alpha.22"), "{problem}");
            assert!(problem.contains("--build 10023"), "{problem}");
        }
        // A build of main has no tag of its own: the version's number is taken once tagged.
        assert!(
            release(&["--version", "0.1.0-alpha.22"])
                .check_build(tags)
                .is_err()
        );
        let bumped = release(&["--version", "0.1.0-alpha.22", "--build", "10023"]);
        assert!(bumped.check_build(tags).is_ok());
    }

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["-c", "user.name=test", "-c", "user.email=test@example.com"])
            .args(["-c", "commit.gpgsign=false", "-c", "tag.gpgsign=false"])
            .args(["-c", "core.hooksPath=/dev/null"])
            .args(args)
            .output()
            .unwrap();
        assert!(
            status.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&status.stderr)
        );
    }

    #[test]
    fn the_checkout_is_a_clean_commit_of_main() {
        let dir = tempfile::tempdir().unwrap();
        let (origin, work) = (dir.path().join("origin.git"), dir.path().join("work"));
        git(
            dir.path(),
            &["init", "-q", "--bare", "-b", "main", "origin.git"],
        );
        git(dir.path(), &["init", "-q", "-b", "main", "work"]);
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().unwrap()],
        );
        let commit = |message| git(&work, &["commit", "-q", "--allow-empty", "-m", message]);
        commit("one");
        git(&work, &["tag", "v0.1.0-alpha.20"]);
        commit("two");
        git(&work, &["tag", "mobile-v0.1.0-alpha.21"]);
        git(&work, &["push", "-q", "origin", "main", "--tags"]);

        let tagged = release(&["--tag", "mobile-v0.1.0-alpha.21"]);
        tagged.check_checkout(&work).unwrap();
        let main = release(&["--version", "0.1.0-alpha.22"]);
        main.check_checkout(&work).unwrap();
        let low = release(&["--version", "0.1.0-alpha.22", "--build", "10021"]);
        assert!(low.check_checkout(&work).is_err());

        // A later commit isn't the tag, and one that isn't on origin's main isn't released.
        commit("three");
        assert!(tagged.check_checkout(&work).is_err());
        let problem = main.check_checkout(&work).unwrap_err().to_string();
        assert!(problem.contains("main"), "{problem}");
        git(&work, &["push", "-q", "origin", "main"]);
        main.check_checkout(&work).unwrap();

        std::fs::write(work.join("edited"), "x").unwrap();
        let problem = main.check_checkout(&work).unwrap_err().to_string();
        assert!(problem.contains("has changes"), "{problem}");
    }
}
