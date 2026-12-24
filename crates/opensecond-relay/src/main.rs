//! `opensecond-relay`: the relay machines dial out to, and the opensecond.ai account directory.
//!
//! Configuration comes from flags and `OPENSECOND_RELAY_*` environment variables
//! (`opensecond-relay serve --help`).

use anyhow::Context as _;
use clap::Parser as _;
use opensecond_relay::cli::{Cli, Command};

fn main() -> anyhow::Result<()> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("cannot start the runtime")?
        .block_on(run())
}

async fn run() -> anyhow::Result<()> {
    let cli = Cli::parse();
    opensecond_relay::init_logs(&cli.log).context("cannot start logging")?;
    match cli.command {
        Command::Serve(serve) => opensecond_relay::serve(serve, opensecond_relay::stop_requested())
            .await
            .context("the relay stopped")?,
    }
    Ok(())
}
