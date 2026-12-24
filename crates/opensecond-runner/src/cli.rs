//! The runner's command line. `run` is the daemon (what the service starts); the rest set it up
//! on this machine: pairing with a server and installing the service in one step (`install`),
//! the service alone, the accounts, and a look at whether it answers.

use std::io::Write as _;
use std::path::Path;
use std::sync::Arc;

use clap::{Args, Parser, Subcommand};

use crate::accounts::{Account, Accounts, Logins, Provider};
use crate::config::Config;
use crate::engine::claude::ClaudeCode;
use crate::pair::{self, PairAsk};
use crate::runner::{Options, Runner};
use crate::service::{self, ServiceCommand};

/// The command line.
#[derive(Debug, Parser)]
#[command(name = "opensecond-runner", version = crate::version(), about = "Runs coding-agent sessions on this machine for an OpenSecond server.")]
pub struct Cli {
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// One command.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// The daemon (what the service starts).
    Run {
        /// Started by the Windows service manager: report to it.
        #[arg(long)]
        service: bool,
    },
    /// Pair with a server (a code from the app's Machines page, "Add a hut"), then install and
    /// start the service. Already paired: installs the service again.
    Install(InstallArgs),
    /// Pair with a server, then install the service unless `--no-service`.
    Pair(PairArgs),
    /// Join a Home of your account as this computer, through the relay, with no code (what the
    /// app runs once this computer is linked to the account as a Device of that Home), then
    /// install the service unless `--no-service`. The account token is read from standard
    /// input, or from `OPENSECOND_ACCOUNT_TOKEN`.
    Join(JoinArgs),
    /// The service alone.
    Service {
        /// install, uninstall, restart or status.
        #[arg(value_parser = ["install", "uninstall", "restart", "status"])]
        action: String,
        /// Replace a service file the runner didn't write.
        #[arg(long)]
        force: bool,
    },
    /// Whether the runner here answers, and with what.
    Status,
    /// Exits 0 when paired (for installers).
    Paired,
    /// The accounts, their use and logins.
    #[command(visible_alias = "account")]
    Accounts {
        /// list (the default), add, login, check or clear.
        #[command(subcommand)]
        action: Option<AccountsCommand>,
    },
    /// The version.
    Version,
}

/// `install`'s options.
#[derive(Debug, Args)]
pub struct InstallArgs {
    /// The server's address.
    #[arg(long, env = "OPENSECOND_SERVER")]
    pub server: Option<String>,
    /// The one-time code from the app.
    #[arg(long = "pair", env = "OPENSECOND_PAIR_CODE")]
    pub code: Option<String>,
    /// The name to ask for (this machine's name when not given).
    #[arg(long)]
    pub name: Option<String>,
    /// Where the machine is, in words.
    #[arg(long)]
    pub place: Option<String>,
    /// The address the server calls this runner at.
    #[arg(long)]
    pub advertise: Option<String>,
    /// Replace a service file the runner didn't write.
    #[arg(long)]
    pub force: bool,
}

/// `pair`'s options.
#[derive(Debug, Args)]
pub struct PairArgs {
    /// The server's address.
    #[arg(long, env = "OPENSECOND_SERVER")]
    pub server: String,
    /// The one-time code from the app.
    #[arg(long, env = "OPENSECOND_PAIR_CODE")]
    pub code: String,
    /// The name to ask for.
    #[arg(long)]
    pub name: Option<String>,
    /// Where the machine is, in words.
    #[arg(long)]
    pub place: Option<String>,
    /// The address the server calls this runner at.
    #[arg(long)]
    pub advertise: Option<String>,
    /// Only pair; leave the service as it is.
    #[arg(long)]
    pub no_service: bool,
}

/// `join`'s options.
#[derive(Debug, Args)]
pub struct JoinArgs {
    /// The Home's relay route, `wss://<relay domain>/v1/sealed/<home id>`.
    #[arg(long)]
    pub relay_url: String,
    /// The Home's public key (base64url), as the account directory lists it.
    #[arg(long)]
    pub home_key: String,
    /// This computer's machine key file, the one linked to the account as a Device of the Home.
    #[arg(long)]
    pub machine_key: std::path::PathBuf,
    /// The runner's name to ask for (this machine's name when not given).
    #[arg(long)]
    pub name: Option<String>,
    /// This computer's name in the Home's device list.
    #[arg(long)]
    pub device_name: Option<String>,
    /// Where the machine is, in words.
    #[arg(long)]
    pub place: Option<String>,
    /// Only join; leave the service as it is.
    #[arg(long)]
    pub no_service: bool,
}

/// `accounts`' subcommands.
#[derive(Debug, Subcommand)]
pub enum AccountsCommand {
    /// The accounts, their use and logins.
    List {
        /// As JSON: id, name, email, plan, use and state of each.
        #[arg(long)]
        json: bool,
    },
    /// Adds an account. With no id, a new Claude subscription folder (`claude-1`, `claude-2`, …)
    /// in the runner's home, signed in at once with Claude Code's own browser sign-in.
    Add {
        /// Its id (letters, digits, - and _); the next free `claude-N` when not given.
        id: Option<String>,
        /// Its name in words (`Claude N` when not given).
        name: Option<String>,
        /// claude (a subscription login), api or bedrock.
        #[arg(long, default_value = "claude")]
        provider: String,
        /// The agent's configuration folder for it (`<runner home>/accounts/<id>` when not given).
        #[arg(long)]
        config_dir: Option<String>,
        /// Tried first when lower.
        #[arg(long)]
        order: Option<i64>,
        /// Only list it; sign in later with `accounts login <id>`.
        #[arg(long)]
        no_login: bool,
    },
    /// Signs an account in (Claude Code's own sign-in, in its folder).
    Login {
        /// The account.
        id: String,
    },
    /// Takes an account off the list (its folder and login stay where they are).
    Remove {
        /// The account.
        id: String,
    },
    /// Looks at every account's use now.
    Check,
    /// Forgets that an account was out.
    Clear {
        /// The account.
        id: String,
    },
}

/// What went wrong with a command, in words for a person.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct CliError(pub String);

impl CliError {
    fn of(e: impl std::fmt::Display) -> Self {
        Self(e.to_string())
    }
}

fn out(s: &str) {
    let mut o = std::io::stdout().lock();
    // Nothing to do when the terminal is gone.
    o.write_all(s.as_bytes())
        .and_then(|()| o.write_all(b"\n"))
        .unwrap_or_default();
}

fn env(k: &str) -> Option<String> {
    std::env::var(k).ok()
}

fn hostname() -> String {
    crate::machine::hostname()
}

/// The settings for this machine.
///
/// # Errors
/// They are wrong.
pub fn config() -> Result<Config, CliError> {
    Config::load(&env, &hostname()).map_err(CliError::of)
}

async fn accounts_of(c: &Config) -> Result<Accounts, CliError> {
    let user = c.user.clone();
    let logins = Logins::new(user, c.secrets_dir(), cfg!(target_os = "macos"));
    let a = Accounts::open(
        c,
        logins,
        Arc::new(ClaudeCode::new(c.agent_command.clone()).with_prompts_dir(c.home.join("prompts"))),
    )
    .await
    .map_err(CliError::of)?;
    a.logins.refresh(&a.list()).await;
    Ok(a)
}

fn show_accounts(a: &Accounts) {
    let pct = |x: Option<f64>| x.map_or_else(|| "   ?".to_owned(), |x| format!("{x:>3.0}%"));
    for x in a.summary() {
        let state = if !x.enabled {
            "off".to_owned()
        } else if !x.logged_in {
            format!("not logged in: opensecond-runner accounts login {}", x.id)
        } else if let Some(e) = &x.error {
            format!("error: {e}")
        } else if let Some(u) = &x.limited_until {
            format!(
                "out until {} ({})",
                u.chars().take(16).collect::<String>(),
                x.limited_why.clone().unwrap_or_default()
            )
        } else {
            "ok".to_owned()
        };
        out(&format!(
            "{:<12} {:<28} {:<26} 5h {}  week {}  {:<8} {state}",
            x.id,
            x.name,
            x.email.clone().unwrap_or_default(),
            pct(x.used5h),
            pct(x.used7d),
            x.provider
        ));
    }
}

/// Signs an account in with Claude Code's own browser sign-in (`claude auth login --claudeai`)
/// in its folder; the runner never sees the login.
async fn login(c: &Config, a: &Accounts, acc: &Account) -> Result<(), CliError> {
    if acc.provider() != Provider::Claude {
        let file = acc.key_file().unwrap_or("(its keyFile)");
        return Err(CliError(format!(
            "{} signs in with a key: put it in {} (only you may read it)",
            acc.name,
            c.secrets_dir().join(file).display()
        )));
    }
    let dir = a.logins.prepare_dir(acc, c.skills_dir.as_deref());
    out(&format!(
        "Signing in \"{}\" (folder {}). A browser page opens: sign in with the right account.",
        acc.name,
        dir.display()
    ));
    let env = a.logins.env_for(acc, c.skills_dir.as_deref());
    let mut cmd = tokio::process::Command::new(&c.agent_command);
    cmd.args(["auth", "login", "--claudeai"]);
    for k in &env.remove {
        cmd.env_remove(k);
    }
    cmd.envs(env.set.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let status = cmd
        .status()
        .await
        .map_err(|e| CliError(format!("cannot start {}: {e}", c.agent_command.display())))?;
    if !status.success() {
        return Err(CliError(format!(
            "the sign-in didn't finish; run `opensecond-runner accounts login {}` again",
            acc.id
        )));
    }
    a.logins.forget(&acc.id);
    a.logins.refresh(std::slice::from_ref(acc)).await;
    let u = a.probe(acc).await;
    match u.as_ref().and_then(|u| u.email.clone()) {
        Some(e) if u.as_ref().is_some_and(|u| u.error.is_none()) => {
            out(&format!("Signed in as {e}."));
        }
        _ => out(&format!(
            "Not signed in yet ({}).",
            u.and_then(|u| u.error)
                .unwrap_or_else(|| "unknown".to_owned())
        )),
    }
    Ok(())
}

/// The next free `claude-N` id.
fn next_claude_id(list: &[Account]) -> (String, u32) {
    // One more than the list is long is always free.
    let n = (1..=u32::try_from(list.len()).unwrap_or(u32::MAX - 1) + 1)
        .find(|n| !list.iter().any(|a| a.id == format!("claude-{n}")))
        .unwrap_or(1);
    (format!("claude-{n}"), n)
}

async fn accounts_command(c: &Config, action: Option<AccountsCommand>) -> Result<(), CliError> {
    let a = accounts_of(c).await?;
    match action.unwrap_or(AccountsCommand::List { json: false }) {
        AccountsCommand::List { json: false } => show_accounts(&a),
        AccountsCommand::List { json: true } => {
            out(&serde_json::to_string_pretty(&a.summary()).map_err(CliError::of)?);
        }
        AccountsCommand::Check => {
            a.probe_all().await;
            show_accounts(&a);
        }
        AccountsCommand::Clear { id } => {
            a.clear_limit(&id).await;
            show_accounts(&a);
        }
        AccountsCommand::Login { id } => {
            let acc = a.get(Some(&id)).ok_or_else(|| {
                let ids: Vec<String> = a.list().into_iter().map(|x| x.id).collect();
                CliError(format!("no account {id}; accounts: {}", ids.join(", ")))
            })?;
            login(c, &a, &acc).await?;
        }
        AccountsCommand::Remove { id } => {
            let Some(gone) = a.remove(&id).await.map_err(CliError::of)? else {
                return Err(CliError(format!("no account {id}")));
            };
            let folder = gone.config_dir.as_deref().map_or_else(String::new, |d| {
                format!(" Its folder {d} and its login stay there.")
            });
            out(&format!("Removed {}.{folder}", gone.id));
        }
        AccountsCommand::Add {
            id,
            name,
            provider,
            config_dir,
            order,
            no_login,
        } => {
            let list = a.try_list().map_err(CliError::of)?;
            let (id, name) = if let Some(id) = id {
                let name = name.unwrap_or_else(|| id.clone());
                (id, name)
            } else {
                let (id, n) = next_claude_id(&list);
                (id, name.unwrap_or_else(|| format!("Claude {n}")))
            };
            if !crate::accounts::list::is_account_id(&id) {
                return Err(CliError(
                    "an account id is letters, digits, - and _".to_owned(),
                ));
            }
            if list.iter().any(|x| x.id == id) {
                return Err(CliError(format!("{id} is already listed")));
            }
            let provider = match provider.as_str() {
                "claude" => Provider::Claude,
                "api" => Provider::Api,
                "bedrock" => Provider::Bedrock,
                _ => return Err(CliError("provider: claude, api or bedrock".to_owned())),
            };
            let config_dir = (provider == Provider::Claude).then(|| {
                config_dir
                    .unwrap_or_else(|| c.home.join("accounts").join(&id).display().to_string())
            });
            let acc = Account {
                id: id.clone(),
                name,
                provider: Some(provider),
                config_dir,
                order,
                ..Account::default()
            };
            a.add(&acc).map_err(CliError::of)?;
            if provider != Provider::Claude {
                out(&format!(
                    "Added {id}. Put its key in {} (see the README).",
                    c.secrets_dir().display()
                ));
            } else if no_login {
                out(&format!(
                    "Added {id}. Sign it in with: opensecond-runner accounts login {id}"
                ));
            } else {
                out(&format!("Added {id}."));
                login(c, &a, &acc).await?;
            }
        }
    }
    Ok(())
}

#[cfg(not(windows))]
const CLAUDE_INSTALL_CMD: &str = "curl -fsSL https://claude.ai/install.sh | bash";
#[cfg(windows)]
const CLAUDE_INSTALL_CMD: &str = "irm https://claude.ai/install.ps1 | iex";

#[cfg(not(windows))]
const ACP_INSTALL_CMD: &str = "curl -fsSL https://antigravity.google/cli/install.sh | bash";
#[cfg(windows)]
const ACP_INSTALL_CMD: &str = "irm https://antigravity.google/cli/install.ps1 | iex";

fn engine_status_lines(c: &Config, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut missing = false;
    let claude_line = if let Some(path) =
        crate::config::resolve_existing_command(&c.agent_command, &c.user, env)
    {
        format!("  claude  available ({})", path.display())
    } else {
        missing = true;
        if c.agent_command == Path::new("claude") {
            format!("  claude  missing (install: {CLAUDE_INSTALL_CMD})")
        } else {
            format!(
                "  claude  missing ({}; install: {CLAUDE_INSTALL_CMD})",
                c.agent_command.display()
            )
        }
    };
    let acp_line = if c.acp_disabled {
        "  acp     disabled".to_owned()
    } else if let Some(acp) = &c.acp {
        if let Some(path) = crate::config::resolve_existing_command(&acp.command, &c.user, env) {
            format!("  acp     available ({})", path.display())
        } else {
            missing = true;
            format!(
                "  acp     missing ({}; install: {ACP_INSTALL_CMD})",
                acp.command.display()
            )
        }
    } else {
        missing = true;
        format!("  acp     missing (install: {ACP_INSTALL_CMD})")
    };
    let mut lines = vec!["Engines:".to_owned(), claude_line, acp_line];
    if missing {
        lines.push(
            "After installing a missing agent, restart the runner service: opensecond-runner service restart"
                .to_owned(),
        );
    }
    lines
}

async fn status_command(c: &Config) -> Result<(), CliError> {
    let ip = c
        .listen
        .first()
        .copied()
        .unwrap_or(std::net::IpAddr::from([127, 0, 0, 1]));
    let ip = if ip.is_unspecified() {
        std::net::IpAddr::from([127, 0, 0, 1])
    } else {
        ip
    };
    let base = format!("http://{}", std::net::SocketAddr::new(ip, c.port));
    let http = crate::client::client().map_err(CliError::of)?;
    let health = http
        .get(format!("{base}/health"))
        .timeout(std::time::Duration::from_secs(5))
        .send()
        .await;
    match health {
        Ok(r) if r.status().is_success() => out(&format!(
            "The runner at {base} answers: {}",
            r.text().await.unwrap_or_default()
        )),
        _ => {
            out(&format!("The runner at {base} doesn't answer."));
            out(&service::status().unwrap_or_else(|e| e.to_string()));
            for line in engine_status_lines(c, &env) {
                out(&line);
            }
            return Err(CliError("not running".to_owned()));
        }
    }
    if c.token().is_some() {
        out(&format!(
            "Paired with {} as {}.",
            c.server.as_deref().unwrap_or("(no server set)"),
            c.name
        ));
    } else {
        out("Not paired yet: opensecond-runner install --server URL --pair CODE");
    }
    for line in engine_status_lines(c, &env) {
        out(&line);
    }
    Ok(())
}

async fn pair_and_install(
    c: &Config,
    ask: Option<PairAsk>,
    install: bool,
    force: bool,
) -> Result<(), CliError> {
    if let Some(ask) = ask {
        let http = crate::client::client().map_err(CliError::of)?;
        let p = pair::pair(c, &ask, &http).await.map_err(CliError::of)?;
        out(&match &p.url {
            Some(url) => format!(
                "Paired with {} as {}; the server calls this runner at {url}.",
                p.server, p.name
            ),
            None => format!(
                "Paired with {} as {}; this runner dials out to the server, which reaches it over that connection.",
                p.server, p.name
            ),
        });
    }
    if install {
        // The settings pairing just wrote.
        let c = config()?;
        let command = ServiceCommand::current(&env).map_err(CliError::of)?;
        out(&service::install(&c, &command, force).map_err(CliError::of)?);
    }
    Ok(())
}

/// Joins the Home through the relay, keeps the runner's name, token and route, and installs
/// the service unless asked not to.
async fn join_and_install(c: &Config, a: JoinArgs, token: String) -> Result<(), CliError> {
    let route = crate::relay::RelayRoute::new(&a.relay_url, &a.home_key, a.machine_key)
        .map_err(CliError::of)?;
    let ask = crate::relay::JoinAsk {
        account_token: token,
        device_name: a.device_name.unwrap_or_else(|| c.name.clone()),
        runner_name: a.name.unwrap_or_else(|| c.name.clone()),
        place: a.place,
    };
    let joined = {
        let route = route.clone();
        tokio::task::spawn_blocking(move || crate::relay::join(&route, &ask))
            .await
            .map_err(CliError::of)?
            .map_err(CliError::of)?
    };
    pair::save_joined(c, &joined.name, &joined.token, &route).map_err(CliError::of)?;
    out(&format!(
        "Joined your Home as {}; this runner reaches it through the relay.",
        joined.name
    ));
    if !a.no_service {
        let c = config()?;
        let command = ServiceCommand::current(&env).map_err(CliError::of)?;
        out(&service::install(&c, &command, false).map_err(CliError::of)?);
    }
    Ok(())
}

/// Runs the daemon until it is asked to stop (a signal, or the service manager). A runner that
/// joined a Home reaches it through the relay's tunnel, which is its server's address.
async fn run(mut c: Config, stop: service::Stop) -> Result<(), CliError> {
    let _tunnel = match c.relay.clone() {
        Some(route) => {
            let tunnel = crate::relay::Tunnel::start(route).map_err(CliError::of)?;
            c.server = Some(tunnel.server());
            Some(tunnel)
        }
        None => None,
    };
    let r = Box::pin(Runner::start(c, Options::default()))
        .await
        .map_err(CliError::of)?;
    tokio::select! {
        () = stop.wait() => tracing::info!("asked to stop; running turns carry on after the next start"),
        () = signal() => tracing::info!("stopping; running turns carry on after the next start"),
    }
    r.close().await;
    Ok(())
}

async fn signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        match (
            signal(SignalKind::terminate()),
            signal(SignalKind::interrupt()),
        ) {
            (Ok(mut term), Ok(mut int)) => {
                tokio::select! {
                    _ = term.recv() => {}
                    _ = int.recv() => {}
                }
            }
            _ => std::future::pending::<()>().await,
        }
    }
    #[cfg(not(unix))]
    {
        if tokio::signal::ctrl_c().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime, CliError> {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .map_err(CliError::of)
}

/// Runs one command.
///
/// # Errors
/// What went wrong, in words.
pub fn main(cli: Cli) -> Result<(), CliError> {
    match cli.command {
        Command::Version => {
            out(crate::version());
            Ok(())
        }
        Command::Run { service: true } => service::run_as_service(|stop| {
            let c = config()?;
            runtime()?.block_on(run(c, stop))
        })
        .map_err(CliError::of),
        Command::Run { service: false } => {
            let c = config()?;
            let (_stopper, stop) = service::stop_pair();
            runtime()?.block_on(run(c, stop))
        }
        Command::Install(a) => {
            let c = config()?;
            let ask = match (a.server, a.code) {
                (Some(server), Some(code)) => Some(PairAsk { server, code, name: a.name, place: a.place, advertise: a.advertise }),
                (None, None) if c.token().is_some() && c.server.is_some() => None,
                _ => return Err(CliError("install needs --server URL and --pair CODE (the code from the app's Machines page, \"Add a hut\")".to_owned())),
            };
            runtime()?.block_on(pair_and_install(&c, ask, true, a.force))
        }
        Command::Pair(a) => {
            let c = config()?;
            let ask = PairAsk {
                server: a.server,
                code: a.code,
                name: a.name,
                place: a.place,
                advertise: a.advertise,
            };
            runtime()?.block_on(pair_and_install(&c, Some(ask), !a.no_service, false))
        }
        Command::Join(a) => {
            let c = config()?;
            let token = match std::env::var("OPENSECOND_ACCOUNT_TOKEN") {
                Ok(token) if !token.trim().is_empty() => token,
                _ => {
                    let mut line = String::new();
                    std::io::stdin()
                        .read_line(&mut line)
                        .map_err(CliError::of)?;
                    line
                }
            };
            let token = token.trim().to_owned();
            if token.is_empty() {
                return Err(CliError(
                    "join reads the account token from standard input (or OPENSECOND_ACCOUNT_TOKEN)"
                        .to_owned(),
                ));
            }
            runtime()?.block_on(join_and_install(&c, a, token))
        }
        Command::Service { action, force } => {
            let c = config()?;
            let said = match action.as_str() {
                "install" => service::install(
                    &c,
                    &ServiceCommand::current(&env).map_err(CliError::of)?,
                    force,
                ),
                "uninstall" => service::uninstall(&c),
                "restart" => service::restart(),
                _ => service::status(),
            };
            out(&said.map_err(CliError::of)?);
            Ok(())
        }
        Command::Status => {
            let c = config()?;
            runtime()?.block_on(status_command(&c))
        }
        Command::Paired => {
            let c = config()?;
            if c.token().is_some() && (c.server.is_some() || c.relay.is_some()) {
                let with = c
                    .relay
                    .as_ref()
                    .map_or_else(|| c.server.clone().unwrap_or_default(), |r| r.url.clone());
                out(&format!("paired with {with} as {}", c.name));
                Ok(())
            } else {
                out("not paired");
                Err(CliError(String::new()))
            }
        }
        Command::Accounts { action } => {
            let c = config()?;
            runtime()?.block_on(accounts_command(&c, action))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_subscription_gets_the_next_free_number() {
        let acc = |id: &str| Account {
            id: id.to_owned(),
            name: id.to_owned(),
            ..Account::default()
        };
        assert_eq!(next_claude_id(&[]).0, "claude-1");
        assert_eq!(
            next_claude_id(&[acc("claude-1"), acc("default"), acc("claude-3")]).0,
            "claude-2"
        );
        assert_eq!(
            next_claude_id(&[acc("claude-1"), acc("claude-2")]).0,
            "claude-3"
        );
    }

    #[test]
    fn the_command_line_takes_what_the_installers_and_the_app_run() {
        for args in [
            &[
                "opensecond-runner",
                "install",
                "--server",
                "https://hut.example.com",
                "--pair",
                "ABCD-1234",
            ][..],
            &["opensecond-runner", "account", "add"],
            &["opensecond-runner", "accounts", "list", "--json"],
            &["opensecond-runner", "account", "remove", "claude-2"],
            &["opensecond-runner", "service", "restart"],
            &["opensecond-runner", "run", "--service"],
        ] {
            assert!(Cli::try_parse_from(args).is_ok(), "{args:?}");
        }
    }

    #[test]
    fn status_engine_lines_report_available_missing_and_disabled() {
        let dir = tempfile::tempdir().unwrap();
        let user = dir.path().join("user");
        let home = dir.path().join("runner");
        let local_bin = user.join(".local").join("bin");
        std::fs::create_dir_all(&local_bin).unwrap();
        std::fs::create_dir_all(&home).unwrap();

        let env_map = |extra: Option<(&str, &str)>| {
            let mut m: std::collections::BTreeMap<String, String> =
                std::collections::BTreeMap::from([
                    ("HOME".to_owned(), user.to_str().unwrap().to_owned()),
                    (
                        "OPENSECOND_RUNNER_HOME".to_owned(),
                        home.to_str().unwrap().to_owned(),
                    ),
                    ("PATH".to_owned(), String::new()),
                ]);
            if let Some((k, v)) = extra {
                m.insert(k.to_owned(), v.to_owned());
            }
            move |k: &str| m.get(k).cloned()
        };

        let missing_env = env_map(None);
        let c = Config::load(&missing_env, "box").unwrap();
        let lines = engine_status_lines(&c, &missing_env);
        assert_eq!(lines[0], "Engines:");
        assert!(lines[1].contains("claude  missing") && lines[1].contains(CLAUDE_INSTALL_CMD));
        assert!(lines[2].contains("acp     missing") && lines[2].contains(ACP_INSTALL_CMD));
        assert!(
            lines
                .iter()
                .any(|l| l.contains("opensecond-runner service restart"))
        );

        let claude = local_bin.join("claude");
        let agy = local_bin.join("agy");
        std::fs::write(&claude, b"").unwrap();
        std::fs::write(&agy, b"").unwrap();
        let c = Config::load(&missing_env, "box").unwrap();
        let lines = engine_status_lines(&c, &missing_env);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(
            lines[1].contains("claude  available")
                && lines[1].contains(&claude.display().to_string())
        );
        assert!(
            lines[2].contains("acp     available") && lines[2].contains(&agy.display().to_string())
        );

        let off_env = env_map(Some(("OPENSECOND_RUNNER_ACP", "off")));
        let c = Config::load(&off_env, "box").unwrap();
        let lines = engine_status_lines(&c, &off_env);
        assert_eq!(lines.len(), 3, "{lines:?}");
        assert!(lines[1].contains("claude  available"));
        assert_eq!(lines[2], "  acp     disabled");

        std::fs::remove_file(&agy).unwrap();
        let c = Config::load(&missing_env, "box").unwrap();
        let lines = engine_status_lines(&c, &missing_env);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[1].contains("claude  available"));
        assert!(lines[2].contains("acp     missing") && lines[2].contains(ACP_INSTALL_CMD));
    }
}
