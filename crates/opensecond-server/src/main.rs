//! `opensecond-server`: serves the OpenSecond API, prints a pairing code and its link (`opensecond-server pair`,
//! or `pair --json` for a program), a runner's pairing code (`opensecond-server pair-runner`) or the
//! machine's id (`opensecond-server id`), links the machine to an opensecond.ai account
//! (`opensecond-server link`, `opensecond-server unlink`), closes the runs with no process behind
//! them (`opensecond-server runs close-stale [--dry-run]`), or exports and verifies `import_rows`
//! and `import_files` into a cold SQLite archive (`opensecond-server archive-imports`).
//!
//! Configuration comes from flags and `OPENSECOND_*` environment variables (`opensecond-server --help`).

use std::io::Write;

use anyhow::Context as _;
use clap::Parser as _;
use opensecond_server::config::{Cli, Command, RunsCommand};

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
    opensecond_server::telemetry::init(&cli.log).context("cannot start logging")?;
    if let Some(warning) = opensecond_env::warning(legacy) {
        tracing::warn!("{warning}");
    }
    match cli.into_command() {
        Command::Serve(config) => {
            opensecond_server::config::warn_legacy_database(&config.database);
            opensecond_server::serve(&config, opensecond_server::shutdown::requested())
                .await
                .context("the server stopped")?;
        }
        Command::Pair(config) => {
            let made = opensecond_server::make_pairing_code(&config)
                .await
                .with_context(|| format!("no pairing code was made in {}", config.database.url))?;
            if config.json {
                let json = made.to_json(&config.database.url);
                writeln!(std::io::stdout(), "{json}").context("cannot print the pairing code")?;
            } else {
                print_pairing(&made, &config.database.url)
                    .context("cannot print the pairing code")?;
            }
        }
        Command::PairRunner(config) => {
            let made = opensecond_server::make_runner_code(&config)
                .await
                .with_context(|| {
                    format!("no runner pairing code was made in {}", config.database.url)
                })?;
            let mut out = std::io::stdout();
            if config.json {
                writeln!(out, "{}", made.to_json())
            } else {
                print_runner_code(&mut out, &made, &config)
            }
            .context("cannot print the runner pairing code")?;
        }
        Command::Id(config) => {
            let id = opensecond_server::machine_id(&config).context("no machine id")?;
            writeln!(std::io::stdout(), "{id}").context("cannot print the machine id")?;
        }
        Command::Link(config) => opensecond_server::link::link(&config, &mut std::io::stdout())
            .await
            .context("the machine was not linked")?,
        Command::Unlink(config) => opensecond_server::link::unlink(&config, &mut std::io::stdout())
            .await
            .context("the machine was not unlinked")?,
        Command::Runs(RunsCommand::CloseStale(config)) => {
            opensecond_server::close_stale::run(&config, &mut std::io::stdout())
                .await
                .with_context(|| format!("no runs were closed in {}", config.database.url))?;
        }
        Command::ArchiveImports(config) => {
            opensecond_server::archive_imports::run(&config, &mut std::io::stdout())
                .await
                .with_context(|| {
                    format!("failed to archive imports from {}", config.db.display())
                })?;
        }
        Command::Model(config) => {
            let each = opensecond_server::set_model(&config)
                .await
                .with_context(|| format!("the model was not set in {}", config.database.url))?;
            let mut out = std::io::stdout();
            for (room, label, own) in each {
                let whose = if own { " (its own)" } else { "" };
                writeln!(out, "{room}: {label}{whose}")
                    .context("cannot print the rooms' models")?;
            }
        }
    }
    Ok(())
}
/// Prints a code made on the command line: the code first, so it is shown whatever else
/// fails, then its link and the link's QR code (dark on light, in colour when the output is a
/// terminal), or why there is no link.
fn print_pairing(
    made: &opensecond_server::CommandLineCode,
    database: &opensecond_db::DatabaseUrl,
) -> anyhow::Result<()> {
    use std::io::IsTerminal as _;
    let stdout = std::io::stdout();
    let colors = stdout.is_terminal();
    let mut out = stdout.lock();
    writeln!(
        out,
        "Pairing code: {} (works once, until {}; in {})",
        made.issued.code,
        made.issued.expires_at.strftime("%H:%M:%S UTC"),
        database.path().display()
    )?;
    let link = match &made.link {
        Ok(link) => link,
        Err(error) => {
            writeln!(
                out,
                "No pairing link ({error}): type this machine's address and the code instead."
            )?;
            return Ok(());
        }
    };
    writeln!(out, "Pairing link: {}", link.to_url())?;
    if link.routes().is_empty() {
        writeln!(
            out,
            "The link names no address: set OPENSECOND_PUBLIC_URL, or listen on an address other \
             devices reach (OPENSECOND_LISTEN), for a device to find this machine from it. Typing \
             the address and the code still works."
        )?;
    }
    let qr =
        opensecond_server::terminal_qr(link, colors).context("cannot draw the link's QR code")?;
    writeln!(out, "Scan it in the OpenSecond app:\n{qr}")?;
    Ok(())
}

/// Prints a runner code made on the command line: the code, the server's address the runner
/// is to use (with a word when only this computer reaches it), and the lines to run on the
/// runner's machine.
fn print_runner_code(
    out: &mut impl Write,
    made: &opensecond_server::RunnerCodeLines,
    config: &opensecond_server::config::PairRunnerConfig,
) -> std::io::Result<()> {
    writeln!(
        out,
        "Runner pairing code: {} (works once, until {}; in {})",
        made.issued.code,
        made.issued.expires_at.strftime("%H:%M:%S UTC"),
        config.database.url.path().display()
    )?;
    writeln!(out, "Server address for the runner: {}", made.server.url)?;
    if !made.server.reachable {
        writeln!(
            out,
            "Only this computer reaches that address. For a runner on another machine, set \
             OPENSECOND_PUBLIC_URL, listen on an address other machines reach (OPENSECOND_LISTEN), \
             or name one with --server."
        )?;
    }
    writeln!(
        out,
        "\nOn the runner's machine, with opensecond-runner installed:\n  {}",
        made.install.command
    )?;
    writeln!(
        out,
        "Or install it too, on macOS and Linux:\n  {}",
        made.install.shell
    )?;
    writeln!(
        out,
        "On Windows, in PowerShell as an administrator:\n  {}",
        made.install.powershell
    )
}
