//! The command line: `cargo xtask <task> [options]`.

use clap::{Parser, Subcommand};

use crate::bundle_hands::HandsArgs;
use crate::release::ReleaseArgs;
use crate::research::ResearchArgs;

/// Repository tasks for OpenSecond, run with `cargo xtask <task>`.
#[derive(Debug, Parser)]
#[command(name = "cargo xtask", bin_name = "cargo xtask", version, about, long_about = None)]
pub(crate) struct Cli {
    /// The task to run.
    #[command(subcommand)]
    pub(crate) task: Task,
}

/// One repository task.
#[derive(Debug, Subcommand)]
pub(crate) enum Task {
    /// Build OpenSecond Hands, the Mac helper, and package it as a signed `OpenSecond Hands.app`.
    ///
    /// Builds `opensecond-hands`, assembles `target/bundle/OpenSecond Hands.app` (Info.plist, binary),
    /// signs it with its entitlements, zips it, and optionally installs it to
    /// ~/Applications with its launch agent, ai.opensecond.hands. Runs on macOS only.
    BundleHands(HandsArgs),

    /// The steps of a GitHub release: tag numbers, notes, the updater's signed feed, a new
    /// update key, the Mac's part, and synced mobile builds (docs/releasing.md).
    Release(ReleaseArgs),

    /// Research pieces in research/: `research new "<title>"` starts one from the
    /// template, filled in and marked as a draft (docs/writing.md).
    Research(ResearchArgs),
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::Cli;

    #[test]
    fn the_command_is_well_formed() {
        Cli::command().debug_assert();
    }

    #[test]
    fn an_unknown_task_is_an_error() {
        let err = Cli::command()
            .try_get_matches_from(["cargo xtask", "bundle-mac"])
            .unwrap_err();
        assert_eq!(err.kind(), clap::error::ErrorKind::InvalidSubcommand);
    }
}
