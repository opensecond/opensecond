//! One uplink connection: dialling, the handshake, and carrying yamux over the WebSocket
//! (`docs/relay.md`, "The machine's connection").

use std::future::poll_fn;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use opensecond_api::relay::{
    Auth, CloseCode, CloseReason, Control, MAX_MESSAGE, MAX_WRITE, VERSION,
};
use opensecond_identity::{Host, MachineName, RelayDomain, SecretKey, UnixMillis};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio::time::{Instant, timeout};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode as WsCloseCode;
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use tokio_util::sync::CancellationToken;

use super::handle::{Outgoing, UplinkHandle};
use super::{Accepted, Outcome};
use crate::config::RelayUplink;

/// Each step of the handshake's deadline.
const STEP: Duration = Duration::from_secs(10);
/// How often the machine pings.
const PING: Duration = Duration::from_secs(20);
/// How long without any frame before the connection is given up.
const SILENCE: Duration = Duration::from_secs(60);
/// The most device connections the relay opens at once on one uplink.
const STREAMS: usize = 256;
/// Each device connection's window.
const WINDOW: usize = 256 * 1024;

/// A byte stream the WebSocket runs over: TLS, or plain for a relay on loopback.
trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

type Socket = tokio_tungstenite::WebSocketStream<Box<dyn Io>>;

/// Why a connection didn't open.
#[derive(Debug)]
pub(super) enum Failure {
    /// The network, TLS or the WebSocket upgrade failed, or a deadline passed.
    Network(String),
    /// The relay closed the handshake with a code.
    Closed(u16, Option<CloseReason>),
}

/// An open, welcomed uplink.
pub(super) struct Connected {
    socket: Socket,
}

/// Dials `relay`, and runs the handshake as `key`, under `name`.
pub(super) async fn connect(
    relay: &RelayUplink,
    tls: Option<&Arc<rustls::ClientConfig>>,
    key: &SecretKey,
    name: &MachineName,
) -> Result<Connected, Failure> {
    let url = relay.url();
    let host = url
        .host_str()
        .unwrap_or_default()
        .trim_start_matches('[')
        .trim_end_matches(']');
    let port = url.port_or_known_default().unwrap_or(443);
    let network = |error: &dyn std::fmt::Display| Failure::Network(error.to_string());
    let tcp = timeout(STEP, TcpStream::connect((host, port)))
        .await
        .map_err(|error| network(&error))?
        .map_err(|error| network(&error))?;
    tcp.set_nodelay(true).unwrap_or(());
    let stream: Box<dyn Io> = match tls {
        Some(tls) => {
            let server = rustls::pki_types::ServerName::try_from(host.to_owned())
                .map_err(|error| network(&error))?;
            let connector = tokio_rustls::TlsConnector::from(Arc::clone(tls));
            Box::new(
                timeout(STEP, connector.connect(server, tcp))
                    .await
                    .map_err(|error| network(&error))?
                    .map_err(|error| network(&error))?,
            )
        }
        None => Box::new(tcp),
    };
    let mut config = WebSocketConfig::default();
    config.max_message_size = Some(MAX_MESSAGE);
    config.max_frame_size = Some(MAX_MESSAGE);
    let (mut socket, _) = timeout(
        STEP,
        tokio_tungstenite::client_async_with_config(url.as_str(), stream, Some(config)),
    )
    .await
    .map_err(|error| network(&error))?
    .map_err(|error| network(&error))?;

    let Control::Hello(hello) = next_control(&mut socket).await? else {
        return Err(Failure::Network(
            "the relay's first message wasn't hello".to_owned(),
        ));
    };
    if hello.version != VERSION {
        return Err(Failure::Network(format!(
            "the relay speaks version {}",
            hello.version
        )));
    }
    let time = UnixMillis::try_from(SystemTime::now()).unwrap_or(UnixMillis::MAX);
    let auth = Auth::sign(key, name.clone(), relay.domain().clone(), &hello, time);
    let text =
        serde_json::to_string(&Control::Auth(Box::new(auth))).map_err(|error| network(&error))?;
    socket
        .send(Message::text(text))
        .await
        .map_err(|error| network(&error))?;
    match next_control(&mut socket).await? {
        Control::Welcome(_) => Ok(Connected { socket }),
        _ => Err(Failure::Network(
            "the relay didn't welcome the machine".to_owned(),
        )),
    }
}

/// The next control message within a step's deadline; a close is the relay's refusal.
async fn next_control(socket: &mut Socket) -> Result<Control, Failure> {
    let deadline = Instant::now() + STEP;
    loop {
        let message = tokio::time::timeout_at(deadline, socket.next())
            .await
            .map_err(|_| Failure::Network("a handshake deadline passed".to_owned()))?;
        match message {
            Some(Ok(Message::Text(text))) => match serde_json::from_str::<Control>(&text) {
                Ok(Control::Unknown) => {}
                Ok(control) => return Ok(control),
                Err(error) => return Err(Failure::Network(error.to_string())),
            },
            Some(Ok(Message::Close(frame))) => {
                let (code, reason) = frame.map_or((1005, None), |frame| {
                    (
                        u16::from(frame.code),
                        frame.reason.parse::<CloseReason>().ok(),
                    )
                });
                return Err(Failure::Closed(code, reason));
            }
            Some(Ok(_)) => {}
            Some(Err(error)) => return Err(Failure::Network(error.to_string())),
            None => {
                return Err(Failure::Network(
                    "the relay closed the connection".to_owned(),
                ));
            }
        }
    }
}

fn yamux_config() -> yamux::Config {
    let mut config = yamux::Config::default();
    // The stream count first: yamux checks the window against it at each call.
    config.set_max_num_streams(STREAMS);
    config.set_max_connection_receive_window(Some(STREAMS * WINDOW));
    config.set_split_send_size(MAX_WRITE);
    config
}

impl Connected {
    /// Carries yamux over the connection until it ends: each stream the relay opens goes to
    /// `accepted` with this connection's handle; text messages from `outgoing` go out before
    /// the bytes that follow them. `draining` stops taking new streams (a newer connection
    /// has them).
    #[expect(
        clippy::too_many_lines,
        reason = "the connection's one loop, every source in it"
    )]
    pub(super) async fn run(
        self,
        accepted: mpsc::Sender<Accepted>,
        handle: UplinkHandle,
        relay: (RelayDomain, Host),
        mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
        draining: Arc<AtomicBool>,
        stop: CancellationToken,
    ) -> Outcome {
        let (relay_domain, relay_host) = relay;
        let Self { socket } = self;
        let (mut sink, mut source) = socket.split();
        let (inner, pump) = tokio::io::duplex(4 * WINDOW);
        let mut connection =
            yamux::Connection::new(inner.compat(), yamux_config(), yamux::Mode::Server);
        let taking = Arc::clone(&draining);
        let accepting = tokio::spawn(async move {
            while let Some(Ok(stream)) = poll_fn(|cx| connection.poll_next_inbound(cx)).await {
                if taking.load(Ordering::Relaxed) {
                    // Dropped unopened: a newer connection takes new streams.
                    continue;
                }
                let id = stream.id().val();
                let next = Accepted {
                    io: stream.compat(),
                    stream: id,
                    uplink: handle.clone(),
                    relay_domain: relay_domain.clone(),
                    relay_host: relay_host.clone(),
                };
                if accepted.send(next).await.is_err() {
                    break;
                }
            }
        });
        let (mut pump_read, mut pump_write) = tokio::io::split(pump);
        let mut buffer = vec![0_u8; MAX_WRITE];
        let mut pings = tokio::time::interval(PING);
        pings.tick().await;
        let mut heard = Instant::now();
        let outcome = loop {
            tokio::select! {
                biased;
                () = stop.cancelled() => {
                    sink.send(Message::Close(None)).await.unwrap_or(());
                    break Outcome::Stopped;
                }
                Some(message) = outgoing.recv() => {
                    let sent = sink.send(Message::text(message.text)).await;
                    if let Some(written) = message.written {
                        written.send(()).unwrap_or(());
                    }
                    if sent.is_err() {
                        break Outcome::Dropped;
                    }
                }
                read = pump_read.read(&mut buffer) => {
                    let Ok(read @ 1..) = read else {
                        break Outcome::Dropped;
                    };
                    if sink.send(Message::binary(buffer[..read].to_vec())).await.is_err() {
                        break Outcome::Dropped;
                    }
                }
                message = source.next() => {
                    heard = Instant::now();
                    match message {
                        Some(Ok(Message::Binary(bytes))) => {
                            if pump_write.write_all(&bytes).await.is_err() {
                                break Outcome::Dropped;
                            }
                        }
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(Control::Drain(drain)) = serde_json::from_str::<Control>(&text) {
                                break Outcome::Drain(drain.within);
                            }
                        }
                        Some(Ok(Message::Close(frame))) => {
                            let (code, reason) = frame.map_or((1005, None), |frame| {
                                (u16::from(frame.code), frame.reason.parse::<CloseReason>().ok())
                            });
                            break Outcome::Closed(code, reason);
                        }
                        Some(Ok(_)) => {}
                        Some(Err(_)) | None => break Outcome::Dropped,
                    }
                }
                _ = pings.tick() => {
                    if heard.elapsed() >= SILENCE {
                        sink.send(Message::Close(None)).await.unwrap_or(());
                        break Outcome::Dropped;
                    }
                    if sink.send(Message::Ping(Vec::new().into())).await.is_err() {
                        break Outcome::Dropped;
                    }
                }
            }
        };
        if let Outcome::Drain(within) = outcome {
            // The old connection's streams finish on it while a new one takes new streams.
            draining.store(true, Ordering::Relaxed);
            let lingering = tokio::spawn(linger(
                sink,
                source,
                pump_read,
                pump_write,
                outgoing,
                stop.clone(),
            ));
            drop(lingering);
            return Outcome::Drain(within);
        }
        accepting.abort();
        outcome
    }
}

/// An old connection after `drain`: it carries its streams' bytes and marks until the relay
/// closes it (4001 `moving` at the latest) or the server stops.
async fn linger(
    mut sink: futures_util::stream::SplitSink<Socket, Message>,
    mut source: futures_util::stream::SplitStream<Socket>,
    mut pump_read: tokio::io::ReadHalf<tokio::io::DuplexStream>,
    mut pump_write: tokio::io::WriteHalf<tokio::io::DuplexStream>,
    mut outgoing: mpsc::UnboundedReceiver<Outgoing>,
    stop: CancellationToken,
) {
    let mut buffer = vec![0_u8; MAX_WRITE];
    loop {
        tokio::select! {
            () = stop.cancelled() => break,
            Some(message) = outgoing.recv() => {
                let sent = sink.send(Message::text(message.text)).await;
                if let Some(written) = message.written {
                    written.send(()).unwrap_or(());
                }
                if sent.is_err() {
                    break;
                }
            }
            read = pump_read.read(&mut buffer) => {
                let Ok(read @ 1..) = read else { break };
                if sink.send(Message::binary(buffer[..read].to_vec())).await.is_err() {
                    break;
                }
            }
            message = source.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    if pump_write.write_all(&bytes).await.is_err() {
                        break;
                    }
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
        }
    }
    sink.send(Message::Close(None)).await.unwrap_or(());
}

/// The TLS configuration for dialling the relay: the web's roots, or the configured CA's.
///
/// # Errors
///
/// When the CA file can't be read or holds no certificate.
pub(crate) fn tls_config(
    ca: Option<&std::path::Path>,
) -> Result<Arc<rustls::ClientConfig>, String> {
    use rustls::pki_types::CertificateDer;
    use rustls::pki_types::pem::PemObject as _;
    let mut roots = rustls::RootCertStore::empty();
    match ca {
        Some(path) => {
            let certificates = CertificateDer::pem_file_iter(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            for certificate in certificates {
                let certificate =
                    certificate.map_err(|error| format!("{}: {error}", path.display()))?;
                roots
                    .add(certificate)
                    .map_err(|error| format!("{}: {error}", path.display()))?;
            }
            if roots.is_empty() {
                return Err(format!("{}: no certificate", path.display()));
            }
        }
        None => roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    }
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|error| error.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(Arc::new(config))
}

/// The close code a relay sent, as the relay protocol reads it.
pub(super) fn relay_code(code: u16) -> Option<CloseCode> {
    CloseCode::try_from(code).ok()
}

/// The WebSocket's own code for a normal close.
pub(super) fn is_normal(code: u16) -> bool {
    code == u16::from(WsCloseCode::Normal)
}
