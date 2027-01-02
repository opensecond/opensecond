//! The commands, one module each.

pub(crate) mod ask;
pub(crate) mod chat;
pub(crate) mod doctor;
pub(crate) mod huts;
pub(crate) mod install;
pub(crate) mod login;
pub(crate) mod mcp;
pub(crate) mod memory;
pub(crate) mod migrate;
pub(crate) mod model;
pub(crate) mod promote;
pub(crate) mod provision;
pub(crate) mod queue;
pub(crate) mod rooms;
pub(crate) mod setup;
pub(crate) mod spaces;
pub(crate) mod status;
pub(crate) mod tasks;
pub(crate) mod uninstall;
pub(crate) mod version;

use clap::CommandFactory as _;

use crate::args::{Cli, Command};
use crate::connect::Connector;
use crate::exit::{CliError, Exit};
use crate::output::Out;

/// Runs the command `cli` names; `terminal`: stdin is a terminal (so `login` may ask, and
/// `ask` doesn't read it).
pub(crate) fn run(
    cli: &Cli,
    connector: &Connector,
    out: &mut Out,
    terminal: bool,
) -> Result<Exit, CliError> {
    let global = &cli.global;
    match &cli.command {
        Command::Login(args) => login::login(connector, global, args, out, terminal),
        Command::Pair(args) => login::pair(connector, global, args, out),
        Command::Logout(args) => login::logout(connector, global, args, out),
        Command::Status => status::run(connector, global, out),
        Command::Doctor(args) => doctor::run(connector, global, args, out),
        Command::Install(args) => install::run(args, out),
        Command::Uninstall(args) => uninstall::run(args, out),
        Command::Migrate(args) => migrate::run(connector, global, args, out),
        Command::Promote(command) => promote::run(&*connector.signed_in(global)?, command, out),
        Command::Provision(command) => {
            provision::run(&*connector.signed_in(global)?, command, out, terminal)
        }
        Command::Huts(command) => huts::run(&*connector.signed_in(global)?, command, out),
        Command::Queue(command) => queue::run(&*connector.signed_in(global)?, command, out),
        Command::Rooms => rooms::run(&*connector.signed_in(global)?, out),
        Command::Model(args) => model::run(&*connector.signed_in(global)?, args, out),
        Command::Ask(args) => ask::run(&connector.signed_in(global)?.into(), args, out, terminal),
        Command::Chat(args) => chat::run(connector, global, args, out, terminal),
        Command::Tasks(args) => tasks::list(&*connector.signed_in(global)?, args, out),
        Command::Task(args) => tasks::show(&*connector.signed_in(global)?, args, out),
        Command::Spaces => spaces::run(&*connector.signed_in(global)?, out),
        Command::Memory(args) => memory::run(connector, global, args, out),
        Command::Mcp(args) => mcp::run(connector, global, args),
        Command::Setup(args) => setup::run(connector, global, args, out),
        Command::Version => version::run(connector, global, out),
        Command::Completions(args) => {
            let mut script = Vec::new();
            clap_complete::generate(args.shell, &mut Cli::command(), "opensecond", &mut script);
            out.stream(&String::from_utf8_lossy(&script))?;
            Ok(Exit::Ok)
        }
    }
}

/// A client error as the command's, said for `hut`'s server.
pub(crate) fn said(
    hut: &dyn crate::hut::Hut,
) -> impl Fn(opensecond_client::Error) -> CliError + '_ {
    move |error| CliError::from_client(&error, &hut.address())
}

#[cfg(test)]
pub(crate) mod fake;
