//! `opensecond`: the command line for a hut. Sign this computer in, check the server and its
//! huts, ask your ember and follow tasks, from a terminal or a script.
//!
//! Every command prints text for a person by default and JSON with `--json`, and ends with an
//! exit code a script can test ([`exit::Exit`]). Colour is used only on a terminal.

mod args;
mod commands;
mod config;
mod connect;
mod credentials;
mod exit;
mod host_install;
mod hut;
mod output;
mod when;

use std::io::IsTerminal as _;
use std::process::ExitCode;

use clap::Parser as _;

use crate::args::Cli;
use crate::config::Dirs;
use crate::connect::Connector;
use crate::exit::Exit;
use crate::output::Out;

fn main() -> ExitCode {
    // SAFETY: first thing in `main`, before the command starts any thread or reads a setting.
    #[expect(
        unsafe_code,
        reason = "reads EMBERHUT_* settings from before the rename; sound before any thread starts"
    )]
    let legacy = unsafe { opensecond_env::adopt() };
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => {
            // Help and the version are answers, on stdout; a wrong command line is a usage error.
            let code = if error.use_stderr() {
                Exit::Usage
            } else {
                Exit::Ok
            };
            if error.print().is_err() {
                return Exit::Failed.into();
            }
            return code.into();
        }
    };
    let mut out = Out::system(cli.global.json, cli.global.color);
    if let Some(warning) = opensecond_env::warning(&legacy) {
        out.note(&warning);
    }
    let outcome = Dirs::from_env().and_then(|dirs| {
        let connector = Connector::new(dirs, credentials::Keychain::system());
        let terminal = std::io::stdin().is_terminal();
        commands::run(&cli, &connector, &mut out, terminal)
    });
    match outcome {
        Ok(code) => code.into(),
        Err(error) => {
            out.error(&error);
            error.exit().into()
        }
    }
}

impl From<Exit> for ExitCode {
    fn from(exit: Exit) -> Self {
        Self::from(exit.code())
    }
}
