//! `opensecond-relay`: the relay machines dial out to, and the opensecond.ai account directory.
//!
//! Configuration comes from flags and `OPENSECOND_RELAY_*` environment variables
//! (`opensecond-relay serve --help`).

use anyhow::Context as _;
use clap::Parser as _;
use opensecond_relay::cli::{Cli, Command};

fn main() -> anyhow::Result<()> {
    // SAFETY: first thing in `main`, before the runtime (or anything else) starts a thread.
    #[expect(
        unsafe_code,
        reason = "reads EMBERHUT_* settings from before the rename; sound before any thread starts"
    )]
    let legacy = unsafe { opensecond_env::adopt() };
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime")?
        .block_on(run(&legacy))
}

async fn run(legacy: &[opensecond_env::Adopted]) -> anyhow::Result<()> {
    let cli = Cli::parse();
    opensecond_relay::init_logs(&cli.log).context("cannot start logging")?;
    if let Some(warning) = opensecond_env::warning(legacy) {
        tracing::warn!("{warning}");
    }
    match cli.command {
        Command::Serve(serve) => opensecond_relay::serve(serve, opensecond_relay::stop_requested())
            .await
            .context("the relay stopped")?,
    }
    Ok(())
}
