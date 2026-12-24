//! The OpenSecond relay (ADR 0007, section 3, and ADR 0008), and the opensecond.ai account directory
//! (ADR 0007, section 5): one binary, `opensecond-relay`, with a thin `main.rs` over this library so
//! tests can build what it serves in-process.
//!
//! - [`gateway`] serves machines' uplinks and devices' sealed connections (`docs/relay.md`): it
//!   copies device bytes onto yamux streams on the machine's uplink without reading them.
//! - [`directory`] lists an account's machines and tells the gateway which machines may connect
//!   (`docs/directory.md`). It checks Clerk's tokens behind
//!   [`AccountVerifier`](directory::AccountVerifier) and keeps its own SQLite file.
//! - [`server`] is the one listener in front of both, over TLS the relay ends itself ([`tls`])
//!   or plain HTTP behind a reverse proxy; [`handover`] passes it to a new process on a planned
//!   restart; [`internal`] is the directory's private interface for gateways in other
//!   processes.
//!
//! `--role all` runs the gateway and the directory in one process, the gateway asking the
//! directory in-process; `--role gateway` runs the gateway alone, with an allow list or the
//! directory's private interface; `--role directory` runs the directory alone.

use std::future::Future;
use std::io::IsTerminal as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::util::{SubscriberInitExt as _, TryInitError};

pub mod cli;
pub mod directory;
pub mod gateway;
pub mod handover;
pub mod internal;
pub mod quic;
pub mod server;
pub mod sim;
pub mod tls;

use cli::{LogFilter, Role, ServeArgs, SettingError};
use directory::{ClerkVerifier, Directory, SystemClock};
use gateway::{AllowList, Authoriser, DirectoryAuthoriser, Gateway, GatewayConfig, Metrics};
use server::{Front, ProxySettings};

/// Why the relay stopped, or never started.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ServeError {
    /// A setting is missing or doesn't fit the others.
    #[error(transparent)]
    Setting(#[from] SettingError),
    /// Clerk's tokens can't be checked with these settings.
    #[error("the account directory can't check Clerk's tokens")]
    Verifier(#[source] directory::ClerkSetupError),
    /// The directory's database couldn't be opened.
    #[error("the account directory's database couldn't be opened")]
    Database(#[source] directory::StoreError),
    /// The allow list can't be read.
    #[error(transparent)]
    AllowList(#[from] gateway::AllowListError),
    /// The directory's private interface can't be used.
    #[error("the directory's private interface can't be used")]
    Remote(#[source] internal::RemoteError),
    /// The certificate and key can't be used.
    #[error(transparent)]
    Tls(#[from] tls::TlsError),
    /// The listening socket couldn't be taken over.
    #[error(transparent)]
    Handover(#[from] handover::HandoverError),
    /// A listen address couldn't be taken.
    #[error("cannot listen on {address}")]
    Bind {
        /// The address.
        address: std::net::SocketAddr,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// Serving failed.
    #[error("serving failed")]
    Serve(#[source] std::io::Error),
}

async fn bind(address: std::net::SocketAddr) -> Result<tokio::net::TcpListener, ServeError> {
    tokio::net::TcpListener::bind(address)
        .await
        .map_err(|source| ServeError::Bind { address, source })
}

/// A quarter of the box's memory, for the copy buffers; 1 GiB when it can't be read.
fn default_buffer_budget() -> usize {
    let total = std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|info| {
            info.lines()
                .find_map(|line| line.strip_prefix("MemTotal:"))
                .and_then(|rest| {
                    rest.trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<usize>()
                        .ok()
                })
        });
    total.map_or(1 << 30, |kib| kib.saturating_mul(1024) / 4)
}

/// Checks the settings that only make sense together.
fn check(args: &ServeArgs) -> Result<(), SettingError> {
    let gateway = &args.gateway;
    match args.role {
        Role::All if gateway.machines.is_some() => {
            return Err(SettingError::Conflict(
                "--role all takes its machines from the directory; run --role gateway with \
                 OPENSECOND_RELAY_MACHINES for an allow list",
            ));
        }
        Role::Gateway if gateway.machines.is_none() && gateway.directory_internal.is_none() => {
            return Err(SettingError::NoAuthoriser);
        }
        Role::Gateway if gateway.machines.is_some() && gateway.directory_internal.is_some() => {
            return Err(SettingError::Conflict(
                "set OPENSECOND_RELAY_MACHINES or OPENSECOND_RELAY_DIRECTORY_INTERNAL, not both",
            ));
        }
        _ => {}
    }
    if gateway.internal_listen.is_some() && args.role == Role::Gateway {
        return Err(SettingError::Conflict(
            "OPENSECOND_RELAY_INTERNAL_LISTEN is for --role directory or --role all",
        ));
    }
    if gateway.directory_internal_ca.is_some() && gateway.directory_internal.is_none() {
        return Err(SettingError::Conflict(
            "OPENSECOND_RELAY_DIRECTORY_INTERNAL_CA requires OPENSECOND_RELAY_DIRECTORY_INTERNAL",
        ));
    }
    if let Some(address) = gateway.internal_listen
        && !internal::is_private(address.ip())
    {
        return Err(SettingError::NotPrivate("OPENSECOND_RELAY_INTERNAL_LISTEN"));
    }
    if let Some(address) = gateway.metrics
        && !internal::is_private(address.ip())
    {
        return Err(SettingError::NotPrivate("OPENSECOND_RELAY_METRICS"));
    }
    if args.quic_listen.is_some() && (args.cert.is_none() || args.key.is_none()) {
        return Err(SettingError::Conflict(
            "OPENSECOND_RELAY_QUIC_LISTEN requires OPENSECOND_RELAY_CERT and OPENSECOND_RELAY_KEY",
        ));
    }
    Ok(())
}

#[expect(
    clippy::too_many_lines,
    reason = "the start, role by role, in the order the parts depend on each other"
)]
/// Serves what `args` asks for until `shutdown` resolves, or a new process takes the listening
/// socket over; then moves what is connected (`drain`) and stops.
///
/// # Errors
///
/// A [`ServeError`] when the relay can't start, or serving fails.
pub async fn serve(
    args: ServeArgs,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    check(&args)?;
    let role = args.role;
    let metrics = Arc::new(Metrics::default());
    let tls_configs = match (&args.cert, &args.key) {
        (Some(cert), Some(key)) => Some(tls::server_configs(
            tls::CertFiles {
                cert: cert.clone(),
                key: key.clone(),
            },
            Arc::clone(&metrics),
        )?),
        _ => None,
    };
    let tls = tls_configs
        .as_ref()
        .map(|configs| Arc::clone(&configs.http1));
    let quic_endpoint = match (args.quic_listen, tls_configs.as_ref()) {
        (Some(address), Some(configs)) => {
            Some((address, quic::bind(address, Arc::clone(&configs.quic))?))
        }
        _ => None,
    };
    let listen = args.listen.unwrap_or_else(|| {
        if tls.is_some() {
            std::net::SocketAddr::from((std::net::Ipv6Addr::UNSPECIFIED, 443))
        } else {
            std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 18980))
        }
    });

    let directory = if matches!(role, Role::All | Role::Directory) {
        let (config, clerk) = args.directory_settings()?;
        let clock = Arc::new(SystemClock);
        let verifier = ClerkVerifier::new(clerk, clock.clone()).map_err(ServeError::Verifier)?;
        Some(
            Directory::open(config, verifier, clock)
                .await
                .map_err(ServeError::Database)?,
        )
    } else {
        None
    };
    let internal_secret = args.gateway.resolve_internal_secret()?;
    if let (Some(address), Some(directory)) = (args.gateway.internal_listen, &directory) {
        if !address.ip().is_loopback() && internal_secret.is_none() {
            tracing::warn!(
                %address,
                "serving the directory's internal interface on a non-loopback address without OPENSECOND_RELAY_INTERNAL_SECRET"
            );
        }
        let listener = bind(address).await?;
        let router = internal::router_with_secret(directory.gateway(), internal_secret.clone());
        tracing::info!(%address, "serving the directory's interface for gateways");
        tokio::spawn(async move {
            if let Err(error) = axum::serve(listener, router).await {
                tracing::error!(%error, "the directory's interface for gateways stopped");
            }
        });
    }

    let gateway = if matches!(role, Role::All | Role::Gateway) {
        let box_name = args.gateway.box_name.clone();
        let authoriser: Arc<dyn Authoriser> = if let Some(path) = &args.gateway.machines {
            AllowList::open(path.clone())?
        } else if let Some(directory) = &directory {
            DirectoryAuthoriser::start(directory.gateway(), box_name).await
        } else if let Some(url) = &args.gateway.directory_internal {
            let non_loopback = url.host_str().is_some_and(|host| {
                let bare = host.trim_start_matches('[').trim_end_matches(']');
                !bare.eq_ignore_ascii_case("localhost")
                    && !bare
                        .parse::<std::net::IpAddr>()
                        .is_ok_and(|ip| ip.is_loopback())
            });
            if (url.scheme() == "https" || non_loopback) && internal_secret.is_none() {
                tracing::warn!(
                    directory = %url,
                    "connecting to a remote directory internal interface without OPENSECOND_RELAY_INTERNAL_SECRET"
                );
            }
            let remote = internal::RemoteDirectory::connect_with_options(
                url.clone(),
                internal::RemoteOptions {
                    secret: internal_secret.clone(),
                    ca: args.gateway.directory_internal_ca.clone(),
                },
            )
            .map_err(ServeError::Remote)?;
            DirectoryAuthoriser::start(remote, box_name).await
        } else {
            return Err(SettingError::NoAuthoriser.into());
        };
        let budget = args
            .gateway
            .buffer_budget
            .and_then(|bytes| usize::try_from(bytes).ok())
            .unwrap_or_else(default_buffer_budget);
        let mut config = GatewayConfig::new(args.domain.clone(), budget);
        config.account_cap = args.directory.account_cap.get();
        config.count_failed_handshakes = !args.gateway.no_handshake_limit;
        Some(Gateway::start(config, authoriser, Arc::clone(&metrics)))
    } else {
        None
    };

    if let Some(address) = args.gateway.metrics {
        let listener = bind(address).await?;
        tracing::info!(%address, "serving metrics");
        tokio::spawn(server::serve_metrics(listener, Arc::clone(&metrics)));
    }

    let taken = if args.gateway.takeover {
        let Some(path) = args.gateway.handover_socket.clone() else {
            return Err(SettingError::Conflict("--takeover needs --handover-socket").into());
        };
        tokio::task::spawn_blocking(move || handover::take(&path))
            .await
            .map_err(|error| ServeError::Serve(std::io::Error::other(error)))?
    } else {
        Err(handover::HandoverError::NoProcess)
    };
    let listener = match taken {
        Ok(taken) => {
            taken.set_nonblocking(true).map_err(ServeError::Serve)?;
            if let Some(gateway) = &gateway {
                gateway.hold_for(gateway.config().timings.drain_within + Duration::from_secs(5));
            }
            tracing::info!("took the listening socket over");
            tokio::net::TcpListener::from_std(taken).map_err(ServeError::Serve)?
        }
        // No process to take it from (the first start): bind it.
        Err(handover::HandoverError::NoProcess) => bind(listen).await?,
        Err(error) => return Err(error.into()),
    };
    let listening = listener.local_addr().map_err(ServeError::Serve)?;
    if tls.is_none() && !listening.ip().is_loopback() {
        tracing::warn!(
            %listening,
            "serving plain HTTP on an address that isn't loopback: put a TLS proxy in front"
        );
    }
    tracing::info!(%listening, role = %role, tls = tls.is_some(), "serving");

    let handed_over = Arc::new(AtomicBool::new(false));
    let (handed, handed_rx) = tokio::sync::oneshot::channel::<()>();
    if let Some(path) = args.gateway.handover_socket.clone() {
        let handoff = handover::Handoff::of(&listener).map_err(ServeError::Serve)?;
        tokio::spawn(async move {
            match handover::give(path, handoff).await {
                Ok(()) => {
                    handed.send(()).ok();
                }
                Err(error) => tracing::error!(%error, "planned restarts can't hand over"),
            }
        });
    }
    let stop = {
        let handed_over = Arc::clone(&handed_over);
        async move {
            tokio::select! {
                () = shutdown => {}
                Ok(()) = handed_rx => handed_over.store(true, Ordering::Relaxed),
            }
        }
    };
    let (stop_tx, stop_rx) = tokio::sync::watch::channel(false);
    let front = Arc::new(Front {
        gateway: gateway.clone(),
        directory: directory.as_ref().map(Directory::router),
        directory_only: role == Role::Directory,
        proxy: ProxySettings {
            trusted: args.gateway.trusted_proxies.clone(),
            header: args.gateway.client_address_header,
        },
        metrics,
    });
    let quic_task = quic_endpoint.map(|(quic_listening, endpoint)| {
        tracing::info!(%quic_listening, "serving HTTP/3 QUIC / WebTransport");
        let mut quic_stop = stop_rx.clone();
        let quic_front = Arc::clone(&front);
        tokio::spawn(async move {
            quic::serve(endpoint, quic_front, async move {
                drop(quic_stop.wait_for(|done| *done).await);
            })
            .await;
        })
    });
    let stop_for_http = async move {
        stop.await;
        stop_tx.send_replace(true);
    };
    server::serve(listener, tls, front, stop_for_http).await;
    if let Some(task) = quic_task {
        drop(task.await);
    }
    if let Some(gateway) = gateway {
        let window = if handed_over.load(Ordering::Relaxed) {
            gateway.config().timings.moving_after
        } else {
            Duration::from_secs(args.gateway.shutdown_grace)
        };
        gateway.hand_over(window).await;
    }
    Ok(())
}

/// Starts writing log lines that pass `filter` to standard error, one line each, coloured only
/// on a terminal. Libraries that log through the `log` crate are captured too.
///
/// # Errors
///
/// [`TryInitError`] when a global subscriber is already set.
pub fn init_logs(filter: &LogFilter) -> Result<(), TryInitError> {
    tracing_subscriber::registry()
        .with(filter.to_env_filter())
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_ansi(std::io::stderr().is_terminal()),
        )
        .try_init()
}

/// Resolves when the process is asked to stop: on Ctrl-C, or on `SIGTERM` (what service
/// managers and `docker stop` send).
pub async fn stop_requested() {
    let interrupt = async {
        if let Err(error) = tokio::signal::ctrl_c().await {
            tracing::error!(%error, "cannot watch for Ctrl-C");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        use tokio::signal::unix::{SignalKind, signal};
        match signal(SignalKind::terminate()) {
            Ok(mut terminate) => {
                terminate.recv().await;
            }
            Err(error) => {
                tracing::error!(%error, "cannot watch for SIGTERM");
                std::future::pending::<()>().await;
            }
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = interrupt => tracing::info!("Ctrl-C: shutting down"),
        () = terminate => tracing::info!("SIGTERM: shutting down"),
    }
}
