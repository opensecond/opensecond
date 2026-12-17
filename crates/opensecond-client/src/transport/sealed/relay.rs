//! [`RelayDial`]: a sealed session's byte stream through the relay (`docs/relay.md`, "Device
//! connections"): TCP, TLS on rustls, then a WebSocket to `/v1/sealed/<machine id>` whose binary
//! messages carry the session's bytes both ways.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use http::Uri;
use mio::net::TcpStream;
use mio::{Events, Interest, Poll, Registry, Token};
use opensecond_api::relay::{DeviceControl, MAX_MESSAGE, MAX_WRITE, SEALED_PATH, Ticket};
use opensecond_identity::{Host, HostError, MachineId, Scheme};
use rustls::pki_types::{CertificateDer, ServerName};
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use tungstenite::client::{IntoClientRequest, client_with_config};
use tungstenite::error::ProtocolError;
use tungstenite::handshake::HandshakeError;
use tungstenite::protocol::frame::coding::CloseCode as WsCloseCode;
use tungstenite::protocol::{CloseFrame, WebSocket, WebSocketConfig};
use tungstenite::{Bytes, Message};

use super::super::{TransportError, TransportErrorKind};
use super::dial::{Dial, RouteBinding, RouteNotice};
use super::error::{RelayClose, SealedError};

/// The header a relay's refusal of an upgrade carries its word in.
const RELAY_ERROR: &str = "opensecond-relay-error";

/// Dials a machine's relay route, `wss://<relay domain>/v1/sealed/<machine id>`.
///
/// The stream is the WebSocket: the device's ticket for the machine first, as a text message
/// ([`Dial::show_ticket`]), then the session's bytes in binary messages of at most 16 KiB each
/// way; a reader concatenates them, and a message over 64 KiB fails the stream. The relay's
/// `drain` messages and close codes come back as [`RouteNotice`]s. A refused upgrade, of any
/// status, is the route failing ([`SealedError::Upgrade`]). No `permessage-deflate` is offered:
/// sealed bytes don't compress.
///
/// TLS runs on rustls with ring, trusting the Mozilla roots, or only the certificate a
/// self-hosted relay is configured with ([`RelayDial::with_root`]).
#[derive(Debug)]
pub struct RelayDial {
    binding: RouteBinding,
    /// The name or address to connect to, without brackets, and the port.
    name: String,
    port: u16,
    /// The URL the upgrade asks for.
    url: String,
    /// `None` only for [`RelayDial::plaintext_loopback`].
    tls: Option<Arc<ClientConfig>>,
}

/// Why a URL isn't a relay route this device can dial.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum RelayUrlError {
    /// Not a URL with a host.
    #[error("not a relay route URL")]
    NotAUrl,
    /// A scheme other than `wss` (or `ws`, in the loopback test mode).
    #[error("a relay route is a wss:// URL")]
    Scheme,
    /// A path other than `/v1/sealed/<machine id>`, a query, or user info.
    #[error("a relay route's path is /v1/sealed/<machine id>")]
    Path,
    /// The host isn't one.
    #[error("the relay route's host isn't valid")]
    Host(#[from] HostError),
    /// A plaintext route to a host that isn't this computer.
    #[error("a plaintext relay route must be a loopback address")]
    NotLoopback,
    /// The configured root certificate can't be used.
    #[error("the relay's root certificate can't be used: {0}")]
    Root(String),
}

impl RelayDial {
    /// Dials `url`, a `wss://` relay route, over TLS that trusts the Mozilla roots.
    ///
    /// # Errors
    ///
    /// [`RelayUrlError`] when `url` isn't a relay route.
    pub fn new(url: &str) -> Result<Self, RelayUrlError> {
        let roots = RootCertStore {
            roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
        };
        Self::secure(url, roots)
    }

    /// Dials `url`, a `wss://` route of a self-hosted relay, over TLS that trusts only `root`,
    /// the CA certificate (DER) the relay's certificate is issued under.
    ///
    /// # Errors
    ///
    /// [`RelayUrlError`] when `url` isn't a relay route, or `root` isn't a usable certificate.
    pub fn with_root(url: &str, root: CertificateDer<'static>) -> Result<Self, RelayUrlError> {
        let mut roots = RootCertStore::empty();
        roots
            .add(root)
            .map_err(|error| RelayUrlError::Root(error.to_string()))?;
        Self::secure(url, roots)
    }

    /// **For tests only**: dials `url`, a `ws://` route on a loopback address, in plaintext.
    /// Nothing of the relay's TLS is checked, so only this computer can be dialled this way.
    ///
    /// # Errors
    ///
    /// [`RelayUrlError::NotLoopback`] for any host but a loopback address or `localhost`;
    /// otherwise as [`RelayDial::new`].
    pub fn plaintext_loopback(url: &str) -> Result<Self, RelayUrlError> {
        let parsed = parse(url, "ws", Scheme::Http)?;
        let loopback = parsed
            .binding
            .host
            .address()
            .is_some_and(|ip| ip.is_loopback())
            || parsed.binding.host.name() == "localhost";
        if !loopback {
            return Err(RelayUrlError::NotLoopback);
        }
        Ok(Self {
            tls: None,
            ..parsed
        })
    }

    fn secure(url: &str, roots: RootCertStore) -> Result<Self, RelayUrlError> {
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| RelayUrlError::Root(error.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let parsed = parse(url, "wss", Scheme::Https)?;
        Ok(Self {
            tls: Some(Arc::new(config)),
            ..parsed
        })
    }

    fn connect(&self, deadline: Instant) -> Result<RelayStream, DialError> {
        let addresses: Vec<SocketAddr> = (self.name.as_str(), self.port)
            .to_socket_addrs()
            .map_err(DialError::Io)?
            .collect();
        let mut poll = Poll::new().map_err(DialError::Io)?;
        let mut events = Events::with_capacity(8);
        let mut tcp = None;
        let mut last = io::Error::new(io::ErrorKind::NotFound, "the relay's name has no address");
        for address in addresses {
            match tcp_connect(&mut poll, &mut events, address, deadline) {
                Ok(stream) => {
                    tcp = Some(stream);
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                    return Err(DialError::Io(error));
                }
                Err(error) => last = error,
            }
        }
        let mut tcp = tcp.ok_or(DialError::Io(last))?;
        tcp.set_nodelay(true).map_err(DialError::Io)?;
        let wire = match &self.tls {
            None => Wire::Plain(tcp),
            Some(config) => {
                let name = ServerName::try_from(self.name.clone()).map_err(|error| {
                    DialError::Io(io::Error::new(io::ErrorKind::InvalidInput, error))
                })?;
                let mut connection = ClientConnection::new(Arc::clone(config), name)
                    .map_err(|error| DialError::Io(io::Error::other(error)))?;
                while connection.is_handshaking() {
                    match connection.complete_io(&mut tcp) {
                        Ok(_) => {}
                        Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                            wait(&mut poll, &mut events, deadline).map_err(DialError::Io)?;
                        }
                        Err(error) => return Err(DialError::Io(error)),
                    }
                }
                Wire::Tls(Box::new(StreamOwned::new(connection, tcp)))
            }
        };
        let request = self
            .url
            .as_str()
            .into_client_request()
            .map_err(DialError::WebSocket)?;
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let mut attempt = client_with_config(request, wire, Some(config));
        let mut socket = loop {
            match attempt {
                Ok((socket, _)) => break socket,
                Err(HandshakeError::Interrupted(middle)) => {
                    wait(&mut poll, &mut events, deadline).map_err(DialError::Io)?;
                    attempt = middle.handshake();
                }
                Err(HandshakeError::Failure(tungstenite::Error::Http(response))) => {
                    return Err(DialError::Upgrade(SealedError::Upgrade {
                        status: response.status().as_u16(),
                        relay_error: response
                            .headers()
                            .get(RELAY_ERROR)
                            .and_then(|value| value.to_str().ok())
                            .map(str::to_owned),
                    }));
                }
                Err(HandshakeError::Failure(error)) => return Err(DialError::WebSocket(error)),
            }
        };
        poll.registry()
            .deregister(socket.get_mut().socket_mut())
            .map_err(DialError::Io)?;
        Ok(RelayStream {
            socket,
            message: Bytes::new(),
            notices: VecDeque::new(),
            unflushed: false,
            ended: false,
        })
    }
}

impl Dial for RelayDial {
    type Stream = RelayStream;

    fn dial(&self, deadline: Instant) -> Result<RelayStream, TransportError> {
        self.connect(deadline).map_err(|error| match error {
            DialError::Io(error) if error.kind() == io::ErrorKind::TimedOut => {
                TransportError::timeout(error).with_kind(TransportErrorKind::NotSent)
            }
            DialError::Io(error) => {
                TransportError::new(error).with_kind(TransportErrorKind::NotSent)
            }
            DialError::WebSocket(error) => {
                TransportError::new(error).with_kind(TransportErrorKind::NotSent)
            }
            DialError::Upgrade(error) => error.into_transport(TransportErrorKind::NotSent),
        })
    }

    fn route(&self) -> RouteBinding {
        self.binding.clone()
    }

    fn show_ticket(&self, stream: &mut RelayStream, ticket: &Ticket) -> io::Result<()> {
        let text =
            serde_json::to_string(&DeviceControl::Ticket(*ticket)).map_err(io::Error::other)?;
        stream.send(Message::text(text))
    }

    fn take_notice(&self, stream: &mut RelayStream) -> Option<RouteNotice> {
        stream.notices.pop_front()
    }

    fn finish(&self, stream: &mut RelayStream) -> io::Result<()> {
        if !stream.ended {
            stream.ended = true;
            let close = CloseFrame {
                code: WsCloseCode::Normal,
                reason: "".into(),
            };
            match stream.socket.close(Some(close)) {
                Ok(())
                | Err(tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed) => {
                }
                Err(error) => return Err(into_io(error)),
            }
            stream.unflushed = true;
        }
        stream.flush()
    }
}

/// How a dial failed.
enum DialError {
    Io(io::Error),
    WebSocket(tungstenite::Error),
    Upgrade(SealedError),
}

/// Reads a relay route URL with `scheme`; the host in its normal form for `normal`.
fn parse(url: &str, scheme: &str, normal: Scheme) -> Result<RelayDial, RelayUrlError> {
    let uri: Uri = url.parse().map_err(|_| RelayUrlError::NotAUrl)?;
    if uri.scheme_str() != Some(scheme) {
        return Err(RelayUrlError::Scheme);
    }
    let authority = uri.authority().ok_or(RelayUrlError::NotAUrl)?;
    if authority.as_str().contains('@') || uri.query().is_some() {
        return Err(RelayUrlError::Path);
    }
    let machine: MachineId = uri
        .path()
        .strip_prefix(SEALED_PATH)
        .and_then(|id| id.parse().ok())
        .ok_or(RelayUrlError::Path)?;
    let host = Host::normalize(authority.as_str(), normal)?;
    let port = authority.port_u16().unwrap_or(normal.default_port());
    let name = host.name();
    let name = name
        .strip_prefix('[')
        .and_then(|inner| inner.strip_suffix(']'))
        .unwrap_or(name)
        .to_owned();
    let url = format!("{scheme}://{}{SEALED_PATH}{machine}", host.as_str());
    Ok(RelayDial {
        binding: RouteBinding {
            machine,
            host: Host::normalize(authority.as_str(), Scheme::Https).unwrap_or(host),
        },
        name,
        port,
        url,
        tls: None,
    })
}

/// A non-blocking connection to `address`, made by `deadline`.
fn tcp_connect(
    poll: &mut Poll,
    events: &mut Events,
    address: SocketAddr,
    deadline: Instant,
) -> io::Result<TcpStream> {
    let mut stream = TcpStream::connect(address)?;
    poll.registry().register(
        &mut stream,
        Token(0),
        Interest::READABLE | Interest::WRITABLE,
    )?;
    let connected = loop {
        if let Err(error) = wait(poll, events, deadline) {
            break Err(error);
        }
        match stream.take_error() {
            Ok(Some(error)) | Err(error) => break Err(error),
            Ok(None) => {}
        }
        match stream.peer_addr() {
            Ok(_) => break Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotConnected => {}
            Err(error) => break Err(error),
        }
    };
    match connected {
        Ok(()) => Ok(stream),
        Err(error) => {
            poll.registry().deregister(&mut stream).unwrap_or(());
            Err(error)
        }
    }
}

/// Waits for the connection's next event, or fails at `deadline`.
fn wait(poll: &mut Poll, events: &mut Events, deadline: Instant) -> io::Result<()> {
    let left = deadline.saturating_duration_since(Instant::now());
    if left.is_zero() {
        return Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "the relay didn't answer in time",
        ));
    }
    poll.poll(events, Some(left))
}

/// The bytes under the WebSocket: TCP, or TLS over it.
#[derive(Debug)]
enum Wire {
    Plain(TcpStream),
    Tls(Box<StreamOwned<ClientConnection, TcpStream>>),
}

impl Wire {
    fn socket_mut(&mut self) -> &mut TcpStream {
        match self {
            Self::Plain(socket) => socket,
            Self::Tls(stream) => &mut stream.sock,
        }
    }
}

impl Read for Wire {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buffer),
            Self::Tls(stream) => stream.read(buffer),
        }
    }
}

impl Write for Wire {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.write(buffer),
            Self::Tls(stream) => stream.write(buffer),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Plain(socket) => socket.flush(),
            Self::Tls(stream) => stream.flush(),
        }
    }
}

/// A device's WebSocket to the relay, as a byte stream: reads give the binary messages' bytes
/// in order, writes go out as binary messages of at most 16 KiB.
#[derive(Debug)]
pub struct RelayStream {
    socket: WebSocket<Wire>,
    /// What is left of the binary message being read.
    message: Bytes,
    notices: VecDeque<RouteNotice>,
    /// A message is buffered that the socket hasn't taken yet.
    unflushed: bool,
    /// The relay's close arrived, or the connection ended.
    ended: bool,
}

impl RelayStream {
    /// Queues `message` and pushes it out as far as the socket takes it.
    fn send(&mut self, message: Message) -> io::Result<()> {
        match self.socket.write(message) {
            Ok(()) => {}
            Err(tungstenite::Error::Io(error)) if error.kind() == io::ErrorKind::WouldBlock => {}
            Err(error) => return Err(into_io(error)),
        }
        self.unflushed = true;
        match self.flush() {
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => Ok(()),
            done => done,
        }
    }
}

impl Read for RelayStream {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            if !self.message.is_empty() {
                let length = buffer.len().min(self.message.len());
                buffer[..length].copy_from_slice(&self.message[..length]);
                self.message = self.message.slice(length..);
                return Ok(length);
            }
            if self.ended {
                return Ok(0);
            }
            match self.socket.read() {
                Ok(Message::Binary(bytes)) => self.message = bytes,
                Ok(Message::Text(text)) => {
                    if let Ok(DeviceControl::Drain(drain)) = serde_json::from_str(&text) {
                        self.notices.push_back(RouteNotice::Drain {
                            within: Duration::from_secs(u64::from(drain.within)),
                        });
                    }
                }
                Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_)) => {}
                Ok(Message::Close(frame)) => {
                    let close = frame.map_or_else(
                        || RelayClose::new(1005, ""),
                        |frame| RelayClose::new(u16::from(frame.code), &frame.reason),
                    );
                    self.notices.push_back(RouteNotice::Closed(close));
                    self.ended = true;
                    // The reply to the close, as far as the socket takes it.
                    match self.socket.flush() {
                        Ok(()) | Err(_) => {}
                    }
                    return Ok(0);
                }
                Err(tungstenite::Error::Io(error)) => return Err(error),
                Err(
                    tungstenite::Error::ConnectionClosed
                    | tungstenite::Error::AlreadyClosed
                    | tungstenite::Error::Protocol(ProtocolError::ResetWithoutClosingHandshake),
                ) => {
                    self.ended = true;
                    return Ok(0);
                }
                Err(error @ tungstenite::Error::Capacity(_)) => {
                    return Err(io::Error::new(io::ErrorKind::InvalidData, error));
                }
                Err(error) => return Err(into_io(error)),
            }
        }
    }
}

impl Write for RelayStream {
    /// Takes at most 16 KiB as one binary message; `WouldBlock` while the socket hasn't taken
    /// the last one, so at most one message waits beyond it.
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        if self.unflushed {
            self.flush()?;
        }
        let length = buffer.len().min(MAX_WRITE);
        if length == 0 {
            return Ok(0);
        }
        self.send(Message::binary(buffer[..length].to_vec()))?;
        Ok(length)
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.socket.flush() {
            Ok(()) => {
                self.unflushed = false;
                Ok(())
            }
            Err(error) => Err(into_io(error)),
        }
    }
}

impl mio::event::Source for RelayStream {
    fn register(
        &mut self,
        registry: &Registry,
        token: Token,
        interests: Interest,
    ) -> io::Result<()> {
        self.socket
            .get_mut()
            .socket_mut()
            .register(registry, token, interests)
    }

    fn reregister(
        &mut self,
        registry: &Registry,
        token: Token,
        interests: Interest,
    ) -> io::Result<()> {
        self.socket
            .get_mut()
            .socket_mut()
            .reregister(registry, token, interests)
    }

    fn deregister(&mut self, registry: &Registry) -> io::Result<()> {
        self.socket.get_mut().socket_mut().deregister(registry)
    }
}

/// tungstenite's error as an [`io::Error`], keeping an io error as it is.
fn into_io(error: tungstenite::Error) -> io::Error {
    match error {
        tungstenite::Error::Io(error) => error,
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed => io::Error::new(
            io::ErrorKind::BrokenPipe,
            "the relay's connection is closed",
        ),
        error => io::Error::other(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "aaaabbbbccccddddeeeeffffgggghhhh";

    #[test]
    fn reads_a_relay_route_and_binds_its_host() {
        let dial = RelayDial::new(&format!("wss://Relay.Example.org:443/v1/sealed/{ID}")).unwrap();
        let route = dial.route();
        assert_eq!(route.host.as_str(), "relay.example.org");
        assert_eq!(route.machine.to_string(), ID);
        assert_eq!(
            route.url(),
            format!("wss://relay.example.org/v1/sealed/{ID}")
        );
        assert_eq!((dial.name.as_str(), dial.port), ("relay.example.org", 443));
        let port = RelayDial::new(&format!("wss://relay.example.org:8443/v1/sealed/{ID}")).unwrap();
        assert_eq!(port.route().host.as_str(), "relay.example.org:8443");
    }

    #[test]
    fn refuses_anything_but_a_relay_route() {
        for url in [
            format!("ws://relay.example.org/v1/sealed/{ID}"),
            format!("https://relay.example.org/v1/sealed/{ID}"),
        ] {
            assert_eq!(
                RelayDial::new(&url).unwrap_err(),
                RelayUrlError::Scheme,
                "{url}"
            );
        }
        for url in [
            format!("wss://relay.example.org/v1/uplink/{ID}"),
            format!("wss://relay.example.org/v1/sealed/{ID}/more"),
            format!("wss://relay.example.org/v1/sealed/{ID}?x=1"),
            format!("wss://user@relay.example.org/v1/sealed/{ID}"),
            "wss://relay.example.org/v1/sealed/short".to_owned(),
        ] {
            assert_eq!(
                RelayDial::new(&url).unwrap_err(),
                RelayUrlError::Path,
                "{url}"
            );
        }
    }

    #[test]
    fn plaintext_is_for_loopback_only() {
        let dial =
            RelayDial::plaintext_loopback(&format!("ws://127.0.0.1:9000/v1/sealed/{ID}")).unwrap();
        assert!(dial.tls.is_none());
        assert_eq!(dial.route().host.as_str(), "127.0.0.1:9000");
        assert!(RelayDial::plaintext_loopback(&format!("ws://[::1]:9000/v1/sealed/{ID}")).is_ok());
        assert_eq!(
            RelayDial::plaintext_loopback(&format!("ws://192.168.1.10:9000/v1/sealed/{ID}"))
                .unwrap_err(),
            RelayUrlError::NotLoopback
        );
        assert_eq!(
            RelayDial::plaintext_loopback(&format!("ws://relay.example.org/v1/sealed/{ID}"))
                .unwrap_err(),
            RelayUrlError::NotLoopback
        );
        assert_eq!(
            RelayDial::plaintext_loopback(&format!("wss://127.0.0.1/v1/sealed/{ID}")).unwrap_err(),
            RelayUrlError::Scheme
        );
    }
}
