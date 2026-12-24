//! The relay's configuration: command-line flags, each with an `OPENSECOND_RELAY_*` environment
//! variable (ADR 0007, section 7), parsed into typed values and checked before anything starts.
//!
//! Nothing secret is configured: the directory checks tokens with Clerk's public keys, which it
//! fetches from the JWKS URL.

use std::fmt;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::PathBuf;
use std::str::FromStr;

use clap::{Args, Parser, Subcommand, ValueEnum};
use opensecond_identity::RelayDomain;
use tracing_subscriber::EnvFilter;
use tracing_subscriber::filter::ParseError;

use crate::directory::{
    ClerkSettings, DirectoryConfig, JwksUrl, KeyTiming, RegionalGateway, RequestLimits,
};
use crate::server::{Cidr, ClientHeader};

/// The `opensecond-relay` command line.
#[derive(Debug, Parser)]
#[command(name = "opensecond-relay", version, about)]
pub struct Cli {
    /// Which log lines to write, as a `tracing` filter (`info`, `opensecond_relay=debug,info`).
    #[arg(
        long,
        env = "OPENSECOND_RELAY_LOG",
        global = true,
        default_value = "info"
    )]
    pub log: LogFilter,
    /// What to do.
    #[command(subcommand)]
    pub command: Command,
}

/// What `opensecond-relay` can do.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Serve the relay's roles.
    Serve(ServeArgs),
}

/// Which parts of the relay a process runs (ADR 0007, section 5).
#[derive(Clone, Copy, Debug, PartialEq, Eq, ValueEnum)]
pub enum Role {
    /// The gateway and the directory together, in one process.
    All,
    /// The gateway alone: machines' uplinks and devices' sealed connections.
    Gateway,
    /// The account directory alone.
    Directory,
}

impl fmt::Display for Role {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::All => "all",
            Self::Gateway => "gateway",
            Self::Directory => "directory",
        })
    }
}

/// How to serve.
#[derive(Clone, Debug, Args)]
pub struct ServeArgs {
    /// What this process runs: `all` (the gateway and the directory together), `gateway`
    /// (with an allow list, or the directory's private interface), or `directory`.
    #[arg(long, env = "OPENSECOND_RELAY_ROLE", value_enum, default_value_t = Role::All)]
    pub role: Role,
    /// The relay domain: the one host name the relay serves, which statements and tickets
    /// name.
    #[arg(long, env = "OPENSECOND_RELAY_DOMAIN")]
    pub domain: RelayDomain,
    /// The address and port to listen on: `[::]:443` when the relay ends TLS itself,
    /// `127.0.0.1:18980` (plain HTTP, behind a reverse proxy that ends TLS) otherwise.
    #[arg(long, env = "OPENSECOND_RELAY_LISTEN")]
    pub listen: Option<SocketAddr>,
    /// The certificate chain for the relay domain (PEM, leaf first). With `--key`, the relay
    /// ends TLS itself, and reads both again when they change.
    #[arg(long, env = "OPENSECOND_RELAY_CERT", requires = "key")]
    pub cert: Option<PathBuf>,
    /// The certificate's private key (PEM).
    #[arg(long, env = "OPENSECOND_RELAY_KEY", requires = "cert")]
    pub key: Option<PathBuf>,
    /// Optional UDP address and port for HTTP/3 QUIC / WebTransport with QUIC connection
    /// migration enabled. Requires `--cert` and `--key`.
    #[arg(long, env = "OPENSECOND_RELAY_QUIC_LISTEN")]
    pub quic_listen: Option<SocketAddr>,
    /// The gateway's settings.
    #[command(flatten)]
    pub gateway: GatewayArgs,
    /// The account directory's settings.
    #[command(flatten)]
    pub directory: DirectoryArgs,
}

/// The gateway's settings, and the listener's.
#[derive(Clone, Debug, Args)]
pub struct GatewayArgs {
    /// The allow list: a file of machine ids, one per line, read again when it changes. With
    /// `--role gateway`, the machines it names may connect, and no others.
    #[arg(long, env = "OPENSECOND_RELAY_MACHINES")]
    pub machines: Option<PathBuf>,
    /// For `--role gateway` without an allow list: the directory's private interface,
    /// `http(s)://<address>[:<port>]`.
    #[arg(long, env = "OPENSECOND_RELAY_DIRECTORY_INTERNAL")]
    pub directory_internal: Option<url::Url>,
    /// For `--role directory` or `--role all`: the private address its interface for gateways
    /// listens on.
    #[arg(long, env = "OPENSECOND_RELAY_INTERNAL_LISTEN")]
    pub internal_listen: Option<SocketAddr>,
    /// Shared bearer secret authenticating the directory's private interface for gateways
    /// (`--internal-listen` on the directory, `--directory-internal` on remote gateways).
    #[arg(
        long,
        env = "OPENSECOND_RELAY_INTERNAL_SECRET",
        hide_env_values = true,
        conflicts_with = "internal_secret_file"
    )]
    pub internal_secret: Option<String>,
    /// File holding the shared bearer secret for the directory's private interface
    /// (surrounding whitespace trimmed).
    #[arg(
        long,
        env = "OPENSECOND_RELAY_INTERNAL_SECRET_FILE",
        value_name = "FILE",
        conflicts_with = "internal_secret"
    )]
    pub internal_secret_file: Option<PathBuf>,
    /// PEM certificate authority file used by `--role gateway` when verifying an HTTPS
    /// `--directory-internal` endpoint with a private or self-signed CA.
    #[arg(
        long,
        env = "OPENSECOND_RELAY_DIRECTORY_INTERNAL_CA",
        value_name = "FILE"
    )]
    pub directory_internal_ca: Option<PathBuf>,
    /// Where to serve the metrics (`GET /metrics`, Prometheus' text format): a private
    /// address. Off unless set.
    #[arg(long, env = "OPENSECOND_RELAY_METRICS")]
    pub metrics: Option<SocketAddr>,
    /// The proxies whose client-address header is believed, as addresses or ranges, repeated
    /// or comma-separated in the variable. Connections from anywhere else count by their own
    /// address.
    #[arg(
        long = "trusted-proxy",
        env = "OPENSECOND_RELAY_TRUSTED_PROXIES",
        value_name = "RANGE",
        value_delimiter = ',',
        default_value = "127.0.0.0/8,::1"
    )]
    pub trusted_proxies: Vec<Cidr>,
    /// The header a trusted proxy puts the client's address in.
    #[arg(
        long,
        env = "OPENSECOND_RELAY_CLIENT_ADDRESS_HEADER",
        value_enum,
        default_value_t = ClientHeader::XForwardedFor
    )]
    pub client_address_header: ClientHeader,
    /// This box's name, which the directory records for the machines it holds.
    #[arg(long = "box", env = "OPENSECOND_RELAY_BOX", default_value = "relay")]
    pub box_name: String,
    /// The Unix socket a planned restart takes the listening socket over. The running process
    /// listens on it; a new one started with `--takeover` takes the socket from it.
    #[arg(long, env = "OPENSECOND_RELAY_HANDOVER_SOCKET")]
    pub handover_socket: Option<PathBuf>,
    /// Take the listening socket from the process serving on `--handover-socket`, instead of
    /// binding it; with no process serving there (the first start), bind it.
    #[arg(long, requires = "handover_socket")]
    pub takeover: bool,
    /// Bytes the box may hold in copy buffers; default a quarter of its memory.
    #[arg(long, env = "OPENSECOND_RELAY_BUFFER_BUDGET")]
    pub buffer_budget: Option<u64>,
    /// Seconds a stop (`SIGTERM`) gives connections to move (`drain`) before it closes them.
    #[arg(long, env = "OPENSECOND_RELAY_SHUTDOWN_GRACE", default_value = "30")]
    pub shutdown_grace: u64,
    /// Count no failed handshakes: for a load test only.
    #[arg(long, env = "OPENSECOND_RELAY_NO_HANDSHAKE_LIMIT", hide = true)]
    pub no_handshake_limit: bool,
}

/// The account directory's settings.
#[derive(Clone, Debug, Args)]
pub struct DirectoryArgs {
    /// The directory's SQLite file, made if it isn't there.
    #[arg(
        long,
        env = "OPENSECOND_RELAY_DATABASE",
        default_value = "directory.db"
    )]
    pub database: PathBuf,
    /// How many machines one account may link.
    #[arg(long, env = "OPENSECOND_RELAY_ACCOUNT_CAP", default_value = "5")]
    pub account_cap: NonZeroU32,
    /// Clerk's issuer, exactly as tokens carry it in `iss` (`https://<Clerk frontend API>`).
    #[arg(long, env = "OPENSECOND_RELAY_CLERK_ISSUER")]
    pub clerk_issuer: Option<String>,
    /// Clerk's JWKS URL (`https://<Clerk frontend API>/.well-known/jwks.json`).
    #[arg(long, env = "OPENSECOND_RELAY_CLERK_JWKS_URL")]
    pub clerk_jwks_url: Option<JwksUrl>,
    /// The `aud` of session tokens: the JWT template's audience.
    #[arg(
        long,
        env = "OPENSECOND_RELAY_CLERK_AUDIENCE",
        default_value = "opensecond-directory"
    )]
    pub clerk_audience: String,
    /// The client id of the native OAuth application (the desktop and the CLI).
    #[arg(long, env = "OPENSECOND_RELAY_CLERK_NATIVE_CLIENT_ID")]
    pub clerk_native_client_id: Option<String>,
    /// The client id of the web app's OAuth application.
    #[arg(long, env = "OPENSECOND_RELAY_CLERK_WEB_CLIENT_ID")]
    pub clerk_web_client_id: Option<String>,
    /// The origins a session token's `azp` may name, repeated or comma-separated in the
    /// variable. A session token without `azp` (a native app's) needs none.
    #[arg(
        long = "clerk-allowed-origin",
        env = "OPENSECOND_RELAY_CLERK_ALLOWED_ORIGINS",
        value_name = "ORIGIN",
        value_delimiter = ','
    )]
    pub clerk_allowed_origins: Vec<String>,
    /// The claim that marks an OAuth access token when its header's `typ` isn't `at+jwt`: one
    /// that access tokens carry and ID and session tokens don't.
    #[arg(
        long,
        env = "OPENSECOND_RELAY_CLERK_ACCESS_TOKEN_CLAIM",
        default_value = "client_id"
    )]
    pub clerk_access_token_claim: String,
    /// Regional gateways known to the directory, as `REGION=URL` (e.g.
    /// `us-east=https://us-east.relay.opensecond.ai,eu-central=https://eu-central.relay.opensecond.ai`),
    /// repeated or comma-separated. Each region matches a gateway's `--box`
    /// (`OPENSECOND_RELAY_BOX`).
    #[arg(
        long = "gateway",
        env = "OPENSECOND_RELAY_GATEWAYS",
        value_name = "REGION=URL",
        value_delimiter = ','
    )]
    pub gateways: Vec<RegionalGateway>,
}

/// A setting the directory needs is missing or empty.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SettingError {
    /// The directory checks Clerk's tokens, so it needs Clerk's issuer and keys.
    #[error("the account directory needs {0}")]
    Missing(&'static str),
    /// A setting is empty.
    #[error("{0} can't be empty")]
    Empty(&'static str),
    /// `--role gateway` needs to know which machines may connect.
    #[error(
        "--role gateway needs OPENSECOND_RELAY_MACHINES (an allow list) or \
         OPENSECOND_RELAY_DIRECTORY_INTERNAL (the directory's private interface)"
    )]
    NoAuthoriser,
    /// Two settings that can't go together.
    #[error("{0}")]
    Conflict(&'static str),
    /// An address that must be private isn't.
    #[error("{0} must be a private address (loopback, a private range, or IPv6 unique-local)")]
    NotPrivate(&'static str),
    /// A file holding a setting couldn't be read.
    #[error("cannot read {path}")]
    Read {
        /// The file.
        path: PathBuf,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
}

impl GatewayArgs {
    /// Resolves the shared bearer secret for the directory's private interface, if configured.
    ///
    /// # Errors
    ///
    /// [`SettingError`] if the secret file can't be read or the secret is empty.
    pub fn resolve_internal_secret(&self) -> Result<Option<String>, SettingError> {
        let raw = if let Some(path) = &self.internal_secret_file {
            std::fs::read_to_string(path).map_err(|source| SettingError::Read {
                path: path.clone(),
                source,
            })?
        } else if let Some(secret) = &self.internal_secret {
            secret.clone()
        } else {
            return Ok(None);
        };
        let trimmed = raw.trim().to_owned();
        if trimmed.is_empty() {
            return Err(SettingError::Empty("OPENSECOND_RELAY_INTERNAL_SECRET"));
        }
        Ok(Some(trimmed))
    }
}

impl ServeArgs {
    /// The directory's settings, and Clerk's.
    ///
    /// # Errors
    ///
    /// A [`SettingError`] when Clerk's issuer or JWKS URL is missing, or a value is empty.
    pub fn directory_settings(&self) -> Result<(DirectoryConfig, ClerkSettings), SettingError> {
        let args = self.directory.clone();
        let issuer = args
            .clerk_issuer
            .ok_or(SettingError::Missing("OPENSECOND_RELAY_CLERK_ISSUER"))?;
        let jwks_url = args
            .clerk_jwks_url
            .ok_or(SettingError::Missing("OPENSECOND_RELAY_CLERK_JWKS_URL"))?;
        let not_empty = |value: String, name: &'static str| {
            if value.trim().is_empty() {
                Err(SettingError::Empty(name))
            } else {
                Ok(value)
            }
        };
        let issuer = not_empty(issuer, "OPENSECOND_RELAY_CLERK_ISSUER")?;
        let audience = not_empty(args.clerk_audience, "OPENSECOND_RELAY_CLERK_AUDIENCE")?;
        let access_token_claim = not_empty(
            args.clerk_access_token_claim,
            "OPENSECOND_RELAY_CLERK_ACCESS_TOKEN_CLAIM",
        )?;
        let client_ids = [args.clerk_native_client_id, args.clerk_web_client_id]
            .into_iter()
            .flatten()
            .filter(|id| !id.trim().is_empty())
            .collect();
        let allowed_origins = args
            .clerk_allowed_origins
            .into_iter()
            .map(|origin| origin.trim().to_owned())
            .filter(|origin| !origin.is_empty())
            .collect();
        let mut seen_regions = std::collections::HashSet::new();
        for gw in &args.gateways {
            if !seen_regions.insert(gw.region.as_str()) {
                return Err(SettingError::Conflict(
                    "OPENSECOND_RELAY_GATEWAYS names the same region twice",
                ));
            }
        }
        let config = DirectoryConfig {
            relay_domain: self.domain.clone(),
            database: args.database,
            account_cap: args.account_cap,
            limits: RequestLimits::default(),
            gateways: args.gateways,
        };
        let clerk = ClerkSettings {
            issuer,
            jwks_url,
            audience,
            client_ids,
            allowed_origins,
            access_token_claim,
            key_timing: KeyTiming::default(),
        };
        Ok((config, clerk))
    }
}

/// A `tracing` filter, checked when it is read.
#[derive(Clone, Debug)]
pub struct LogFilter(String);

impl LogFilter {
    /// The filter, ready for the subscriber.
    #[must_use]
    pub fn to_env_filter(&self) -> EnvFilter {
        // The text was parsed strictly when this value was made, so nothing is lost here.
        EnvFilter::builder().parse_lossy(&self.0)
    }
}

impl FromStr for LogFilter {
    type Err = InvalidLogFilter;

    fn from_str(filter: &str) -> Result<Self, Self::Err> {
        EnvFilter::try_new(filter).map_err(InvalidLogFilter)?;
        Ok(Self(filter.to_owned()))
    }
}

/// The text is not a log filter.
#[derive(Debug, thiserror::Error)]
#[error("not a log filter: {0}")]
pub struct InvalidLogFilter(ParseError);

#[cfg(test)]
mod tests {
    use clap::CommandFactory as _;

    use super::*;

    fn serve(args: &[&str]) -> ServeArgs {
        let mut all = vec!["opensecond-relay", "serve"];
        all.extend_from_slice(args);
        let Command::Serve(serve) = Cli::try_parse_from(all).unwrap().command;
        serve
    }

    #[test]
    fn the_command_line_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn the_directory_role_takes_its_settings_and_defaults() {
        let args = serve(&[
            "--role",
            "directory",
            "--domain",
            "relay.example",
            "--clerk-issuer",
            "https://clerk.example",
            "--clerk-jwks-url",
            "https://clerk.example/.well-known/jwks.json",
            "--clerk-native-client-id",
            "native",
            "--clerk-allowed-origin",
            "https://app.example, https://www.example",
        ]);
        assert_eq!(args.role, Role::Directory);
        assert_eq!(args.listen, None);
        assert_eq!(args.gateway.trusted_proxies.len(), 2);
        assert_eq!(
            args.gateway.client_address_header,
            ClientHeader::XForwardedFor
        );
        let (config, clerk) = args.directory_settings().unwrap();
        assert_eq!(config.account_cap.get(), 5);
        assert_eq!(config.relay_domain.as_str(), "relay.example");
        assert_eq!(clerk.audience, "opensecond-directory");
        assert_eq!(clerk.access_token_claim, "client_id");
        assert_eq!(clerk.client_ids, ["native"]);
        assert_eq!(
            clerk.allowed_origins,
            ["https://app.example", "https://www.example"]
        );
    }

    #[test]
    fn settings_that_mix_up_kinds_of_token_stop_the_start() {
        use std::sync::Arc;

        use crate::directory::{ClerkSetupError, ClerkVerifier, SystemClock};

        let base = [
            "--role",
            "directory",
            "--domain",
            "relay.example",
            "--clerk-issuer",
            "https://clerk.example",
            "--clerk-jwks-url",
            "https://clerk.example/.well-known/jwks.json",
            "--clerk-native-client-id",
            "native",
        ];
        let verifier = |extra: &[&str]| {
            let mut args = base.to_vec();
            args.extend_from_slice(extra);
            let (_, clerk) = serve(&args).directory_settings().unwrap();
            ClerkVerifier::new(clerk, Arc::new(SystemClock))
        };
        assert!(verifier(&[]).is_ok());
        assert!(matches!(
            verifier(&["--clerk-audience", "native"]),
            Err(ClerkSetupError::AudienceIsAClient)
        ));
        assert!(matches!(
            verifier(&["--clerk-access-token-claim", "azp"]),
            Err(ClerkSetupError::SharedClaim(_))
        ));
    }

    #[test]
    fn clerk_settings_are_required_for_the_directory() {
        let args = serve(&["--role", "directory", "--domain", "relay.example"]);
        assert!(matches!(
            args.directory_settings(),
            Err(SettingError::Missing("OPENSECOND_RELAY_CLERK_ISSUER"))
        ));
    }

    #[test]
    fn regional_gateways_and_internal_secret_are_parsed_and_deduplicated() {
        let args = serve(&[
            "--role",
            "all",
            "--domain",
            "relay.example",
            "--clerk-issuer",
            "https://clerk.example",
            "--clerk-jwks-url",
            "https://clerk.example/.well-known/jwks.json",
            "--internal-listen",
            "127.0.0.1:18981",
            "--internal-secret",
            "  shared-secret  ",
            "--gateway",
            "us-east=https://us-east.relay.example,eu-central=https://eu-central.relay.example/",
        ]);
        let (config, _) = args.directory_settings().unwrap();
        assert_eq!(config.gateways.len(), 2);
        assert_eq!(config.gateways[0].region, "us-east");
        assert_eq!(config.gateways[0].url, "https://us-east.relay.example");
        assert_eq!(config.gateways[1].region, "eu-central");
        assert_eq!(config.gateways[1].url, "https://eu-central.relay.example");
        assert_eq!(
            args.gateway.resolve_internal_secret().unwrap().as_deref(),
            Some("shared-secret")
        );

        let dup = serve(&[
            "--role",
            "directory",
            "--domain",
            "relay.example",
            "--clerk-issuer",
            "https://clerk.example",
            "--clerk-jwks-url",
            "https://clerk.example/.well-known/jwks.json",
            "--gateway",
            "eu-central=https://a.example",
            "--gateway",
            "EU-CENTRAL=https://b.example",
        ]);
        assert!(matches!(
            dup.directory_settings(),
            Err(SettingError::Conflict(_))
        ));

        let dir = tempfile::tempdir().unwrap();
        let secret_path = dir.path().join("secret");
        std::fs::write(&secret_path, "from-file\n").unwrap();
        let from_file = serve(&[
            "--role",
            "gateway",
            "--domain",
            "eu-central.relay.example",
            "--directory-internal",
            "https://dir.example",
            "--internal-secret-file",
            secret_path.to_str().unwrap(),
        ]);
        assert_eq!(
            from_file
                .gateway
                .resolve_internal_secret()
                .unwrap()
                .as_deref(),
            Some("from-file")
        );
    }

    #[test]
    fn the_role_defaults_to_all_and_bad_values_are_refused() {
        assert_eq!(serve(&["--domain", "relay.example"]).role, Role::All);
        let with_quic = serve(&[
            "--domain",
            "relay.example",
            "--quic-listen",
            "127.0.0.1:4443",
        ]);
        assert_eq!(
            with_quic.quic_listen,
            Some("127.0.0.1:4443".parse().unwrap())
        );
        for bad in [
            ["--domain", "relay.example:443"].as_slice(),
            &["--domain", "relay.example", "--account-cap", "0"],
            &[
                "--domain",
                "relay.example",
                "--clerk-jwks-url",
                "http://clerk.example/jwks",
            ],
        ] {
            let mut all = vec!["opensecond-relay", "serve"];
            all.extend_from_slice(bad);
            assert!(Cli::try_parse_from(all).is_err(), "{bad:?}");
        }
    }
}
