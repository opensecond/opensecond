//! `cargo xtask`: repository tasks for OpenSecond, written in Rust so they run wherever cargo does.
//!
//! Each task is one variant of [`cli::Task`] and one module (`bundle-hands` is
//! [`bundle_hands`], `release` [`release`], `research` [`research`]); common macOS signing and
//! cargo build helpers live in [`bundle_macos`].

mod bundle_hands;
mod bundle_macos;
mod cli;
mod cmd;
mod files;
mod release;
mod research;
mod workspace;

use clap::Parser as _;

use crate::cli::{Cli, Task};

fn main() -> anyhow::Result<()> {
    // SAFETY: first thing in `main`, before the task starts any thread or reads a setting.
    #[expect(
        unsafe_code,
        reason = "reads EMBERHUT_* settings from before the rename; sound before any thread starts"
    )]
    let legacy = unsafe { opensecond_env::adopt() };
    if let Some(warning) = opensecond_env::warning(&legacy) {
        say(&warning);
    }
    match Cli::parse().task {
        Task::BundleHands(args) => bundle_hands::run(&args),
        Task::Release(args) => release::run(&args),
        Task::Research(args) => research::run(&args),
    }
}

/// Prints one progress line for the person running the task.
#[expect(
    clippy::print_stderr,
    reason = "progress lines for the person at the terminal are this tool's output"
)]
fn say(line: &str) {
    eprintln!("xtask: {line}");
}
