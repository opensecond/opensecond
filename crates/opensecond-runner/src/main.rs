//! `opensecond-runner`: runs coding-agent sessions on this machine for an OpenSecond server.
//!
//! Settings come from `config.json` in the runner's home (`OPENSECOND_RUNNER_HOME`) and a few
//! environment variables (`opensecond-runner --help`). Logs go to standard output, which the
//! service appends to the runner's log; `OPENSECOND_RUNNER_LOG` sets their level (`info` by default).

use clap::Parser as _;
use tracing_subscriber::EnvFilter;

fn main() -> std::process::ExitCode {
    // SAFETY: first thing in `main`, before the runner starts any thread or reads a setting.
    #[expect(
        unsafe_code,
        reason = "reads EMBERHUT_* settings from before the rename; sound before any thread starts"
    )]
    let legacy = unsafe { opensecond_env::adopt() };
    let cli = opensecond_runner::cli::Cli::parse();
    let filter =
        EnvFilter::try_from_env("OPENSECOND_RUNNER_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    // A Windows service has no console: it writes the runner's log itself.
    let log_file = matches!(
        cli.command,
        opensecond_runner::cli::Command::Run { service: true }
    )
    .then(|| opensecond_runner::cli::config().ok())
    .flatten()
    .and_then(|c| {
        let path = opensecond_runner::service::log_file(&c);
        std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .ok()
    });
    // Logging set up twice is the only failure here; the first one stands.
    let started = match log_file {
        Some(file) => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(false)
            .with_target(false)
            .with_writer(std::sync::Mutex::new(file))
            .try_init(),
        None => tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
            .with_target(false)
            .try_init(),
    };
    started.unwrap_or_default();
    if let Some(warning) = opensecond_env::warning(&legacy) {
        tracing::warn!("{warning}");
    }
    match opensecond_runner::cli::main(cli) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            if !e.0.is_empty() {
                tracing::error!("{e}");
            }
            std::process::ExitCode::FAILURE
        }
    }
}
