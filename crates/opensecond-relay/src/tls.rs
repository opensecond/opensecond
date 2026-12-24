//! TLS for the relay domain, when the relay ends it itself (ADR 0007, section 3): the
//! certificate chain and key are read from PEM files and read again when they change, so any
//! ACME client can renew them in place. ALPN is `http/1.1` only.

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime};

use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;

use crate::gateway::Metrics;

/// How often the files are looked at for a change.
const POLL: Duration = Duration::from_secs(30);

/// The certificate and key can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum TlsError {
    /// A file can't be read.
    #[error("cannot read {path}")]
    Read {
        /// The file.
        path: PathBuf,
        /// Why not.
        #[source]
        source: std::io::Error,
    },
    /// A file isn't PEM, or holds no certificate or key.
    #[error("{path} holds no {what} in PEM")]
    Pem {
        /// The file.
        path: PathBuf,
        /// What was expected in it.
        what: &'static str,
    },
    /// The key isn't one rustls can sign with, or doesn't match the certificate.
    #[error("the key can't be used with the certificate")]
    Key(#[source] rustls::Error),
    /// The TLS settings were refused.
    #[error("the TLS settings were refused")]
    Config(#[source] rustls::Error),
}

/// The files the certificate comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CertFiles {
    /// The certificate chain, leaf first.
    pub cert: PathBuf,
    /// The private key.
    pub key: PathBuf,
}

fn read_pem(path: &Path) -> Result<Vec<u8>, TlsError> {
    std::fs::read(path).map_err(|source| TlsError::Read {
        path: path.to_owned(),
        source,
    })
}

/// Reads the certificate and key in `files`.
///
/// # Errors
///
/// A [`TlsError`] when a file can't be read or used.
pub fn load(files: &CertFiles) -> Result<CertifiedKey, TlsError> {
    let cert_pem = read_pem(&files.cert)?;
    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(&cert_pem)
        .filter_map(Result::ok)
        .collect();
    if certs.is_empty() {
        return Err(TlsError::Pem {
            path: files.cert.clone(),
            what: "certificate",
        });
    }
    let key_pem = read_pem(&files.key)?;
    let key = PrivateKeyDer::from_pem_slice(&key_pem).map_err(|_| TlsError::Pem {
        path: files.key.clone(),
        what: "private key",
    })?;
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = rustls::crypto::ring::default_provider();
    CertifiedKey::from_der(certs, key, &provider).map_err(TlsError::Key)
}

/// The certificate in use, swapped when its files change.
pub struct Reloading {
    current: RwLock<Arc<CertifiedKey>>,
}

impl fmt::Debug for Reloading {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Reloading").finish_non_exhaustive()
    }
}

impl ResolvesServerCert for Reloading {
    fn resolve(&self, _hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(
            &self
                .current
                .read()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        ))
    }
}

impl Reloading {
    fn set(&self, key: CertifiedKey) {
        *self
            .current
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Arc::new(key);
    }
}

fn modified(files: &CertFiles) -> Option<(SystemTime, SystemTime)> {
    let cert = std::fs::metadata(&files.cert).ok()?.modified().ok()?;
    let key = std::fs::metadata(&files.key).ok()?.modified().ok()?;
    Some((cert, key))
}

/// TLS configurations for both HTTP/1.1 `WebSockets` and HTTP/3 QUIC / WebTransport, sharing the
/// same hot-reloading certificate resolver.
#[derive(Clone)]
pub struct TlsConfigs {
    /// HTTP/1.1 TLS configuration (`alpn = ["http/1.1"]`).
    pub http1: Arc<rustls::ServerConfig>,
    /// HTTP/3 QUIC TLS 1.3 configuration (`alpn = ["h3"]`).
    pub quic: Arc<quinn::crypto::rustls::QuicServerConfig>,
}

impl fmt::Debug for TlsConfigs {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TlsConfigs").finish_non_exhaustive()
    }
}

/// The server's TLS settings over `files`, and the task that reloads them when they change
/// (and on `SIGHUP`). A reload that fails keeps the certificate in use.
///
/// # Errors
///
/// A [`TlsError`] when the files can't be used at start.
pub fn server_config(
    files: CertFiles,
    metrics: Arc<Metrics>,
) -> Result<Arc<rustls::ServerConfig>, TlsError> {
    server_config_polling(files, metrics, POLL)
}

/// [`server_config`], returning both HTTP/1.1 and HTTP/3 QUIC server configs sharing one
/// hot-reloading certificate resolver.
///
/// # Errors
///
/// A [`TlsError`] when the files can't be used at start.
pub fn server_configs(files: CertFiles, metrics: Arc<Metrics>) -> Result<TlsConfigs, TlsError> {
    server_configs_polling(files, metrics, POLL)
}

/// [`server_config`], looking at the files every `poll` (tests shorten it).
///
/// # Errors
///
/// A [`TlsError`] when the files can't be used at start.
pub fn server_config_polling(
    files: CertFiles,
    metrics: Arc<Metrics>,
    poll: Duration,
) -> Result<Arc<rustls::ServerConfig>, TlsError> {
    Ok(server_configs_polling(files, metrics, poll)?.http1)
}

/// [`server_configs`], looking at the files every `poll` (tests shorten it).
///
/// # Errors
///
/// A [`TlsError`] when the files can't be used at start.
pub fn server_configs_polling(
    files: CertFiles,
    metrics: Arc<Metrics>,
    poll: Duration,
) -> Result<TlsConfigs, TlsError> {
    let resolver = Arc::new(Reloading {
        current: RwLock::new(Arc::new(load(&files)?)),
    });
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut http1 = rustls::ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .map_err(TlsError::Config)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
    http1.alpn_protocols = vec![b"http/1.1".to_vec()];
    let mut quic_tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(TlsError::Config)?
        .with_no_client_auth()
        .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
    quic_tls.alpn_protocols = vec![b"h3".to_vec()];
    quic_tls.max_early_data_size = 0;
    let quic = quinn::crypto::rustls::QuicServerConfig::try_from(quic_tls)
        .map_err(|err| TlsError::Config(rustls::Error::General(err.to_string())))?;
    let weak = Arc::downgrade(&resolver);
    tokio::spawn(async move {
        let mut seen = modified(&files);
        let mut tick = tokio::time::interval(poll);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await;
        #[cfg(unix)]
        let mut hangup =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::hangup()).ok();
        loop {
            #[cfg(unix)]
            let forced = {
                let hangup_signal = async {
                    match hangup.as_mut() {
                        Some(hangup) => hangup.recv().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    _ = tick.tick() => false,
                    _ = hangup_signal => true,
                }
            };
            #[cfg(not(unix))]
            let forced = {
                tick.tick().await;
                false
            };
            let Some(resolver) = weak.upgrade() else {
                break;
            };
            let now = modified(&files);
            if !forced && now == seen {
                continue;
            }
            seen = now;
            match load(&files) {
                Ok(key) => {
                    resolver.set(key);
                    metrics.tls_reload(true);
                    tracing::info!("reloaded the certificate");
                }
                Err(error) => {
                    metrics.tls_reload(false);
                    tracing::error!(%error, "cannot reload the certificate; keeping the one in use");
                }
            }
        }
    });
    Ok(TlsConfigs {
        http1: Arc::new(http1),
        quic: Arc::new(quic),
    })
}
