//! The sealed transport against a fake relay and machine on loopback: a WebSocket server
//! thread per connection that reads the optional ticket, runs `opensecond_sealed::Machine` over
//! the binary messages, and answers inner HTTP/1.1 requests on a yamux server polled on the
//! same thread.

use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::io::{self, Read};
use std::net::{TcpListener, TcpStream};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};

use ::http::{HeaderMap, Method, StatusCode};
use futures::executor::LocalPool;
use futures::io::{AsyncReadExt, AsyncWriteExt};
use futures::task::LocalSpawnExt;
use opensecond_api::auth::AuthReply;
use opensecond_api::connect::MachineIdentity;
use opensecond_api::relay::{self, DeviceCloseCode, DeviceControl};
use opensecond_api::sealed::{PAIR_FINISH, PAIR_START, PairFinish, PairStart, PairStartAnswer};
use opensecond_identity::{
    Base64Bytes, CodeHash, Host, PublicKey, RelayDomain, Role, Scheme, SecretKey, TicketId,
    UnixMillis,
};
use opensecond_sealed::pairing::MachinePairing;
use opensecond_sealed::{Decision, Machine, MachineConfig, MachineEvent, SharedReplayCache};
use tungstenite::handshake::server::{Request as Upgrade, Response as Upgraded};
use tungstenite::protocol::CloseFrame;
use tungstenite::{Message, WebSocket};

use super::io::{Pipe, PipeState, unix_now};
use super::*;
use crate::transport::{Body, Request, Timeouts, Transport, TransportErrorKind};

// The fake relay and machine.

/// What the machine decides about the device.
#[derive(Debug, Clone, Copy)]
enum Decide {
    Device,
    Pairing,
    Refuse(CloseCode),
}

/// How the fake behaves on each connection.
#[derive(Debug, Clone)]
struct Script {
    speaks: Vec<u8>,
    decide: Decide,
    /// The relay closes the connection after the first message, with this code and reason.
    relay_close: Option<(u16, &'static str)>,
    /// How long the machine waits before message 2.
    message2_delay: Duration,
    /// The outstanding pairing codes.
    codes: Vec<&'static str>,
    /// The relay sends `drain` once the session is open.
    drain: bool,
}

impl Default for Script {
    fn default() -> Self {
        Self {
            speaks: vec![1],
            decide: Decide::Device,
            relay_close: None,
            message2_delay: Duration::ZERO,
            codes: Vec::new(),
            drain: false,
        }
    }
}

/// A request the machine read.
#[derive(Debug, Clone)]
struct Seen {
    method: String,
    path: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Seen {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// What the fake saw, for the tests to check.
#[derive(Debug, Default)]
struct Log {
    connections: usize,
    /// The first text message of each connection, if it had one.
    tickets: Vec<Option<String>>,
    /// Each connection's offered version.
    offered: Vec<u8>,
    /// Each upgrade's `Sec-WebSocket-Extensions`.
    extensions: Vec<Option<String>>,
    requests: Vec<Seen>,
    /// Sessions whose first request came as early data.
    early: usize,
    pongs: usize,
    finishes: usize,
}

#[derive(Debug)]
struct FakeShared {
    key: SecretKey,
    static_key: StaticKey,
    replay_cache: SharedReplayCache,
    host: Host,
    script: Script,
    log: Mutex<Log>,
}

struct Fake {
    url: String,
    shared: Arc<FakeShared>,
}

impl Fake {
    fn start(script: Script) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let key = SecretKey::from_bytes(&[7; 32]);
        let static_key = StaticKey::generate(&key, Role::Machine, unix_now()).unwrap();
        let url = format!("ws://127.0.0.1:{port}/v1/sealed/{}", key.machine_id());
        let shared = Arc::new(FakeShared {
            host: Host::normalize(&format!("127.0.0.1:{port}"), Scheme::Https).unwrap(),
            key,
            static_key,
            replay_cache: SharedReplayCache::default(),
            script,
            log: Mutex::new(Log::default()),
        });
        let serving = Arc::clone(&shared);
        thread::spawn(move || {
            for socket in listener.incoming() {
                let Ok(socket) = socket else { return };
                let shared = Arc::clone(&serving);
                thread::spawn(move || serve(socket, &shared));
            }
        });
        Self { url, shared }
    }

    fn log(&self) -> MutexGuard<'_, Log> {
        self.shared.log.lock().unwrap()
    }

    fn machine_key(&self) -> PublicKey {
        self.shared.key.public_key()
    }
}

/// A ticket the fake machine signs.
fn ticket(fill: u8) -> relay::Ticket {
    relay::Ticket::sign(
        &SecretKey::from_bytes(&[7; 32]),
        RelayDomain::normalize("relay.test").unwrap(),
        TicketId::from_bytes([fill; 16]),
        UnixMillis::new(4_102_444_800_000).unwrap(),
    )
}

/// One connection's machine side, shared with its request handlers.
struct Connection {
    shared: Arc<FakeShared>,
    hash: Cell<Option<[u8; 32]>>,
    pairing: RefCell<Option<MachinePairing>>,
    close: Cell<Option<CloseCode>>,
    freeze: Cell<bool>,
    paired: Cell<bool>,
    timers: Rc<RefCell<Vec<(Instant, Waker)>>>,
}

#[expect(
    clippy::too_many_lines,
    clippy::result_large_err,
    reason = "the fake relay and machine read best as one loop; the upgrade callback's error is tungstenite's"
)]
fn serve(socket: TcpStream, shared: &Arc<FakeShared>) {
    let mut extensions = None;
    let upgrade = |request: &Upgrade, response: Upgraded| {
        extensions = request
            .headers()
            .get("sec-websocket-extensions")
            .map(|value| value.to_str().unwrap().to_owned());
        Ok(response)
    };
    let Ok(mut ws) = tungstenite::accept_hdr(socket, upgrade) else {
        return;
    };
    ws.get_mut()
        .set_read_timeout(Some(Duration::from_millis(2)))
        .unwrap();
    let script = shared.script.clone();
    let first = loop {
        match ws.read() {
            Ok(message @ (Message::Text(_) | Message::Binary(_))) => break message,
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if would_block(&error) => {}
            Err(_) => return,
        }
    };
    let mut input = Vec::new();
    {
        let mut log = shared.log.lock().unwrap();
        log.connections += 1;
        log.extensions.push(extensions);
        match first {
            Message::Text(text) => log.tickets.push(Some(text.to_string())),
            other => {
                log.tickets.push(None);
                input.push(other.into_data().to_vec());
            }
        }
    }
    if let Some((code, reason)) = script.relay_close {
        relay_end(&mut ws, code, reason);
        return;
    }
    let mut machine = Machine::with_replay_cache(
        MachineConfig {
            static_key: shared.static_key.clone(),
            machine: shared.key.machine_id(),
            relay_host: shared.host.clone(),
            speaks: script.speaks.clone(),
        },
        shared.replay_cache.clone(),
    );
    let connection = Rc::new(Connection {
        shared: Arc::clone(shared),
        hash: Cell::new(None),
        pairing: RefCell::new(None),
        close: Cell::new(None),
        freeze: Cell::new(false),
        paired: Cell::new(false),
        timers: Rc::new(RefCell::new(Vec::new())),
    });
    let pipe = Rc::new(RefCell::new(PipeState::default()));
    let mut pool = LocalPool::new();
    let spawner = pool.spawner();
    let mut yamux_config = yamux::Config::default();
    yamux_config
        .set_max_num_streams(64)
        .set_max_connection_receive_window(Some(64 * 256 * 1024));
    let mut server =
        yamux::Connection::new(Pipe(Rc::clone(&pipe)), yamux_config, yamux::Mode::Server);
    let handlers = spawner.clone();
    let serving = Rc::clone(&connection);
    spawner
        .spawn_local(async move {
            while let Some(Ok(stream)) =
                futures::future::poll_fn(|context| server.poll_next_inbound(context)).await
            {
                handlers
                    .spawn_local(handle(stream, Rc::clone(&serving)))
                    .unwrap();
            }
        })
        .unwrap();
    let mut first_preamble = true;
    let mut decided = false;
    let mut message2_sent = false;
    let started = Instant::now();
    loop {
        if started.elapsed() > Duration::from_secs(20) {
            return;
        }
        let bytes = if input.is_empty() {
            match ws.read() {
                Ok(Message::Binary(bytes)) => Some(bytes.to_vec()),
                Ok(Message::Close(_)) => return,
                Ok(_) => None,
                Err(tungstenite::Error::Io(error)) if would_block(&error) => None,
                Err(_) => return,
            }
        } else {
            Some(input.remove(0))
        };
        if let Some(bytes) = bytes {
            if first_preamble {
                first_preamble = false;
                shared.log.lock().unwrap().offered.push(bytes[4]);
            }
            if machine.receive(&bytes, unix_now()).is_err() {
                send(&mut ws, &machine.take_output());
                relay_end(&mut ws, 4499, "reason=reset");
                return;
            }
            let output = machine.take_output();
            if !output.is_empty() {
                if decided {
                    shared.log.lock().unwrap().pongs += 1;
                } else if !message2_sent {
                    message2_sent = true;
                    thread::sleep(script.message2_delay);
                }
                send(&mut ws, &output);
            }
            let mut just_decided = false;
            while let Some(event) = machine.poll_event() {
                match event {
                    MachineEvent::Declined => {
                        send(&mut ws, &machine.take_output());
                        relay_end(&mut ws, 1000, "");
                        return;
                    }
                    MachineEvent::Hello { handshake_hash, .. } => {
                        connection.hash.set(Some(handshake_hash));
                        let decision = match script.decide {
                            Decide::Device => Decision::Accept {
                                kind: AcceptKind::Device,
                                ticket: Some(sealed_ticket(&ticket(2))),
                            },
                            Decide::Pairing => Decision::Accept {
                                kind: AcceptKind::Pairing,
                                ticket: None,
                            },
                            Decide::Refuse(code) => Decision::Refuse(code),
                        };
                        machine.decide(decision).unwrap();
                        decided = true;
                        just_decided = true;
                        if let Decision::Refuse(_) = decision {
                            send(&mut ws, &machine.take_output());
                            relay_end(&mut ws, 1000, "");
                            return;
                        }
                        if script.drain {
                            send(&mut ws, &machine.take_output());
                            ws.send(Message::text(r#"{"type":"drain","within":0}"#))
                                .unwrap();
                        }
                    }
                    MachineEvent::Data(bytes) => {
                        if just_decided {
                            just_decided = false;
                            shared.log.lock().unwrap().early += 1;
                        }
                        let mut pipe = pipe.borrow_mut();
                        pipe.inbound.extend(bytes);
                        if let Some(reader) = pipe.reader.take() {
                            reader.wake();
                        }
                    }
                    MachineEvent::Closed(_) => {
                        relay_end(&mut ws, 1000, "");
                        return;
                    }
                    MachineEvent::Pong(_)
                    | MachineEvent::EarlyData0Rtt {
                        rejected: Some(_), ..
                    } => {}
                    MachineEvent::EarlyData0Rtt {
                        data,
                        rejected: None,
                    } => {
                        shared.log.lock().unwrap().early += 1;
                        let mut pipe = pipe.borrow_mut();
                        pipe.inbound.extend(data);
                        if let Some(waker) = pipe.reader.take() {
                            waker.wake();
                        }
                    }
                }
            }
        }
        let now = Instant::now();
        connection.timers.borrow_mut().retain(|(at, waker)| {
            if now >= *at {
                waker.wake_by_ref();
                false
            } else {
                true
            }
        });
        pool.run_until_stalled();
        let outbound = std::mem::take(&mut pipe.borrow_mut().outbound);
        if !outbound.is_empty() {
            machine.send(&outbound).unwrap();
        }
        if connection.paired.take() {
            machine.paired();
        }
        if let Some(code) = connection.close.take() {
            machine.close(code, "");
            send(&mut ws, &machine.take_output());
            relay_end(&mut ws, 1000, "");
            return;
        }
        send(&mut ws, &machine.take_output());
        if connection.freeze.get() {
            // Silent from now on: neither reads nor answers, as a dead connection.
            thread::sleep(Duration::from_secs(5));
            return;
        }
    }
}

fn would_block(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
    )
}

fn sealed_ticket(ticket: &relay::Ticket) -> opensecond_sealed::Ticket {
    opensecond_sealed::Ticket {
        id: ticket.id,
        expires: ticket.expires,
        signature: ticket.signature,
    }
}

fn send(ws: &mut WebSocket<TcpStream>, bytes: &[u8]) {
    for chunk in bytes.chunks(16 * 1024) {
        if ws.send(Message::binary(chunk.to_vec())).is_err() {
            return;
        }
    }
}

/// The relay closes the device's connection with `code`.
fn relay_end(ws: &mut WebSocket<TcpStream>, code: u16, reason: &str) {
    let frame = CloseFrame {
        code: code.into(),
        reason: reason.to_owned().into(),
    };
    if ws.close(Some(frame)).is_err() {
        return;
    }
    let until = Instant::now() + Duration::from_millis(500);
    while Instant::now() < until {
        match ws.read() {
            Ok(_) => {}
            Err(tungstenite::Error::Io(error)) if would_block(&error) => {}
            Err(_) => return,
        }
    }
}

/// Wakes when the fake's loop sees its moment pass.
struct Sleep {
    at: Instant,
    timers: Rc<RefCell<Vec<(Instant, Waker)>>>,
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        if Instant::now() >= self.at {
            return Poll::Ready(());
        }
        self.timers
            .borrow_mut()
            .push((self.at, context.waker().clone()));
        Poll::Pending
    }
}

fn sleep(connection: &Connection, wait: Duration) -> Sleep {
    Sleep {
        at: Instant::now() + wait,
        timers: Rc::clone(&connection.timers),
    }
}

/// Reads one HTTP/1.1 request from an inner stream.
async fn read_request(stream: &mut yamux::Stream) -> Option<Seen> {
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    let end = loop {
        if let Some(at) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
            break at + 4;
        }
        let length = stream.read(&mut buffer).await.ok()?;
        if length == 0 {
            return None;
        }
        bytes.extend_from_slice(&buffer[..length]);
    };
    let head = String::from_utf8(bytes[..end].to_vec()).ok()?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next()?.split(' ');
    let method = first.next()?.to_owned();
    let path = first.next()?.to_owned();
    let headers: Vec<(String, String)> = lines
        .filter(|line| !line.is_empty())
        .filter_map(|line| line.split_once(": "))
        .map(|(name, value)| (name.to_ascii_lowercase(), value.to_owned()))
        .collect();
    let mut seen = Seen {
        method,
        path,
        headers,
        body: bytes[end..].to_vec(),
    };
    if let Some(length) = seen
        .header("content-length")
        .map(|length| length.parse::<usize>().unwrap())
    {
        while seen.body.len() < length {
            let read = stream.read(&mut buffer).await.ok()?;
            if read == 0 {
                return None;
            }
            seen.body.extend_from_slice(&buffer[..read]);
        }
    } else if seen.header("transfer-encoding") == Some("chunked") {
        let mut raw = std::mem::take(&mut seen.body);
        loop {
            if let Some(body) = dechunk(&raw) {
                seen.body = body;
                break;
            }
            let read = stream.read(&mut buffer).await.ok()?;
            if read == 0 {
                return None;
            }
            raw.extend_from_slice(&buffer[..read]);
        }
    }
    Some(seen)
}

/// A whole chunked body, once `raw` holds its last chunk.
fn dechunk(mut raw: &[u8]) -> Option<Vec<u8>> {
    let mut body = Vec::new();
    loop {
        let line = raw.windows(2).position(|window| window == b"\r\n")?;
        let size = usize::from_str_radix(std::str::from_utf8(&raw[..line]).ok()?, 16).ok()?;
        raw = &raw[line + 2..];
        if size == 0 {
            return raw.starts_with(b"\r\n").then_some(body);
        }
        if raw.len() < size + 2 {
            return None;
        }
        body.extend_from_slice(&raw[..size]);
        raw = &raw[size + 2..];
    }
}

async fn write(stream: &mut yamux::Stream, bytes: &[u8]) {
    stream.write_all(bytes).await.unwrap_or(());
    stream.flush().await.unwrap_or(());
}

async fn answer(stream: &mut yamux::Stream, status: u16, body: &[u8]) {
    let head = format!(
        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    write(stream, head.as_bytes()).await;
    write(stream, body).await;
}

async fn chunk(stream: &mut yamux::Stream, bytes: &[u8]) {
    write(stream, format!("{:x}\r\n", bytes.len()).as_bytes()).await;
    write(stream, bytes).await;
    write(stream, b"\r\n").await;
}

const CHUNKED_HEAD: &[u8] = b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";

#[expect(clippy::too_many_lines, reason = "one route table of the fake machine")]
async fn handle(mut stream: yamux::Stream, connection: Rc<Connection>) {
    let Some(request) = read_request(&mut stream).await else {
        return;
    };
    connection
        .shared
        .log
        .lock()
        .unwrap()
        .requests
        .push(request.clone());
    let path = request.path.as_str();
    match path {
        "/api/state" => answer(&mut stream, 200, b"{}").await,
        "/upload" => {
            let body = format!("{{\"got\":{}}}", request.body.len());
            answer(&mut stream, 200, body.as_bytes()).await;
        }
        "/chunked" => {
            write(&mut stream, CHUNKED_HEAD).await;
            for part in [&b"one "[..], b"two ", b"three"] {
                chunk(&mut stream, part).await;
            }
            write(&mut stream, b"0\r\n\r\n").await;
        }
        "/until-close" => {
            write(
                &mut stream,
                b"HTTP/1.1 200 OK\r\nconnection: close\r\n\r\nall of it",
            )
            .await;
        }
        "/stream" => {
            write(&mut stream, CHUNKED_HEAD).await;
            for line in 0..20 {
                chunk(&mut stream, format!("data: {line}\n\n").as_bytes()).await;
                sleep(&connection, Duration::from_millis(10)).await;
            }
            write(&mut stream, b"0\r\n\r\n").await;
        }
        "/big" => {
            let body = vec![b'z'; 600 * 1024];
            answer(&mut stream, 200, &body).await;
        }
        "/quiet" => {
            write(&mut stream, CHUNKED_HEAD).await;
            chunk(&mut stream, b"before ").await;
            sleep(&connection, Duration::from_millis(600)).await;
            chunk(&mut stream, b"after").await;
            write(&mut stream, b"0\r\n\r\n").await;
        }
        "/freeze" => {
            write(&mut stream, CHUNKED_HEAD).await;
            chunk(&mut stream, b"and then nothing").await;
            connection.freeze.set(true);
            sleep(&connection, Duration::from_secs(30)).await;
        }
        "/sign-out" => {
            answer(&mut stream, 200, b"{}").await;
            connection.close.set(Some(CloseCode::SignedOut));
        }
        "/bye" => {
            answer(&mut stream, 200, b"{}").await;
            connection.close.set(Some(CloseCode::GoingAway));
        }
        PAIR_START => {
            let start: PairStart = serde_json::from_slice(&request.body).unwrap();
            let codes: Vec<CodeHash> = connection
                .shared
                .script
                .codes
                .iter()
                .map(|code| CodeHash::of_typed(code))
                .collect();
            let (pairing, started) = MachinePairing::answer(
                &connection.shared.key.machine_id(),
                connection.hash.get().unwrap(),
                &start.shares.map(Base64Bytes::into_bytes),
                &codes,
            )
            .unwrap();
            *connection.pairing.borrow_mut() = Some(pairing);
            let reply = PairStartAnswer {
                ok: true,
                status: 200,
                shares: started.shares.map(Base64Bytes::new),
                confirms: started.confirms.map(Base64Bytes::new),
            };
            answer(&mut stream, 200, &serde_json::to_vec(&reply).unwrap()).await;
        }
        PAIR_FINISH => {
            connection.shared.log.lock().unwrap().finishes += 1;
            let finish: PairFinish = serde_json::from_slice(&request.body).unwrap();
            let right = connection
                .pairing
                .borrow()
                .as_ref()
                .is_some_and(|pairing| pairing.check(finish.slot, finish.confirm.as_bytes()));
            if right {
                connection.paired.set(true);
                let reply = serde_json::json!({
                    "ok": true, "status": 200, "access": "acc-one", "refresh": "ref-one",
                    "device": 7, "expires": "2026-12-01T00:00:00Z",
                    "machine": MachineIdentity::of(connection.shared.key.public_key()),
                    "ticket": ticket(3),
                });
                answer(&mut stream, 200, &serde_json::to_vec(&reply).unwrap()).await;
            } else {
                let reply = serde_json::json!({
                    "ok": false, "status": 401,
                    "error": "That code isn't right. Check it, or make a new one.",
                });
                answer(&mut stream, 401, &serde_json::to_vec(&reply).unwrap()).await;
            }
        }
        _ => {
            let body = format!("{{\"path\":\"{path}\"}}");
            answer(&mut stream, 200, body.as_bytes()).await;
        }
    }
    stream.close().await.unwrap_or(());
}

// The device.

fn static_key() -> StaticKey {
    StaticKey::generate(&SecretKey::from_bytes(&[9; 32]), Role::Device, unix_now()).unwrap()
}

fn open_with(
    fake: &Fake,
    config: SealedConfig,
    tickets: Arc<dyn TicketStore>,
) -> Sealed<RelayDial> {
    Sealed::open(
        RelayDial::plaintext_loopback(&fake.url).unwrap(),
        config,
        tickets,
    )
    .unwrap()
}

fn open(fake: &Fake) -> Sealed<RelayDial> {
    open_with(
        fake,
        SealedConfig::device(static_key()).with_pinned(fake.machine_key()),
        Arc::new(MemoryTickets::new()),
    )
}

fn timeouts() -> Timeouts {
    Timeouts::default()
        .with_connect(Duration::from_secs(5))
        .with_read(Duration::from_secs(5))
}

fn request(method: Method, path: &str) -> Request<'static> {
    Request::new(method, path.parse().unwrap())
}

/// The answer to `GET path`, whole.
fn get(
    sealed: &Sealed<RelayDial>,
    path: &str,
) -> Result<(StatusCode, HeaderMap, String), TransportError> {
    let answer = sealed.send(request(Method::GET, path), timeouts())?;
    let (status, headers, mut body) = answer.into_parts();
    let mut text = String::new();
    body.read_to_string(&mut text)?;
    Ok((status, headers, text))
}

/// The session's reason for ending, once it has ended.
fn ended(sealed: &Sealed<RelayDial>) -> SessionOutcome {
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(outcome) = sealed.outcome() {
            return outcome;
        }
        assert!(Instant::now() < until, "the session didn't end");
        thread::sleep(Duration::from_millis(5));
    }
}

fn reason(error: &TransportError) -> SealedError {
    SealedError::find(error)
        .cloned()
        .unwrap_or_else(|| panic!("no sealed reason in {error:?}"))
}

#[test]
fn a_get_goes_through_the_session_with_the_machines_host() {
    let fake = Fake::start(Script::default());
    let sealed = open(&fake);
    let (status, _, body) = get(&sealed, "/api/state").unwrap();
    assert_eq!((status, body.as_str()), (StatusCode::OK, "{}"));
    assert_eq!(
        sealed.wait_open(Duration::from_secs(1)).unwrap(),
        AcceptKind::Device
    );
    assert_eq!(sealed.version(), Some(1));
    assert_eq!(sealed.machine_key(), Some(fake.machine_key()));
    let log = fake.log();
    let seen = &log.requests[0];
    assert_eq!(
        (seen.method.as_str(), seen.path.as_str()),
        ("GET", "/api/state")
    );
    assert_eq!(
        seen.header("host"),
        Some(fake.shared.key.machine_id().to_string().as_str())
    );
    assert_eq!(seen.header("connection"), Some("close"));
    assert_eq!(seen.header("accept-encoding"), None);
    assert_eq!(log.extensions, [None], "no permessage-deflate is offered");
    assert_eq!(sealed.base_url(), fake.url.replace("ws://", "wss://"));
}

#[test]
fn the_first_request_goes_as_early_data() {
    let fake = Fake::start(Script {
        message2_delay: Duration::from_millis(150),
        ..Script::default()
    });
    let sealed = open(&fake);
    assert_eq!(sealed.state(), SessionState::Opening);
    let (status, _, _) = get(&sealed, "/api/state").unwrap();
    assert_eq!(status, StatusCode::OK);
    assert_eq!(fake.log().early, 1, "the request arrived with message 3");
}

#[test]
fn concurrent_requests_share_one_session() {
    let fake = Fake::start(Script::default());
    let sealed = Arc::new(open(&fake));
    let workers: Vec<_> = (0..12)
        .map(|n| {
            let sealed = Arc::clone(&sealed);
            thread::spawn(move || get(&sealed, &format!("/echo?n={n}")).unwrap().2)
        })
        .collect();
    for (n, worker) in workers.into_iter().enumerate() {
        assert_eq!(
            worker.join().unwrap(),
            format!("{{\"path\":\"/echo?n={n}\"}}")
        );
    }
    assert_eq!(fake.log().connections, 1);
    assert_eq!(fake.log().requests.len(), 12);
}

#[test]
fn bodies_of_every_framing_arrive_whole() {
    let fake = Fake::start(Script::default());
    let sealed = open(&fake);
    assert_eq!(get(&sealed, "/chunked").unwrap().2, "one two three");
    assert_eq!(get(&sealed, "/until-close").unwrap().2, "all of it");
    let big = get(&sealed, "/big").unwrap().2;
    assert_eq!(big.len(), 600 * 1024, "beyond one stream's window");
    let (_, headers, events) = get(&sealed, "/stream").unwrap();
    assert_eq!(headers["content-type"], "text/event-stream");
    let expected = (0..20)
        .map(|line| format!("data: {line}\n\n"))
        .collect::<Vec<_>>()
        .concat();
    assert_eq!(events, expected);
    let upload =
        request(Method::POST, "/upload").with_body(Body::Bytes(Cow::Owned(vec![1; 40_000])));
    let mut answer = sealed.send(upload, timeouts()).unwrap();
    let mut text = String::new();
    answer.body_mut().read_to_string(&mut text).unwrap();
    assert_eq!(text, "{\"got\":40000}");
    let streamed = request(Method::POST, "/upload")
        .with_body(Body::Stream(Box::new(io::Cursor::new(vec![2; 70_000]))));
    let mut answer = sealed.send(streamed, timeouts()).unwrap();
    let mut text = String::new();
    answer.body_mut().read_to_string(&mut text).unwrap();
    assert_eq!(text, "{\"got\":70000}");
    let log = fake.log();
    let chunked = log.requests.last().unwrap();
    assert_eq!(chunked.header("transfer-encoding"), Some("chunked"));
}

#[test]
fn the_ticket_goes_first_and_the_new_one_is_kept() {
    let fake = Fake::start(Script::default());
    let tickets = Arc::new(MemoryTickets::new());
    let machine = fake.shared.key.machine_id();
    tickets.save(&machine, &fake.shared.host, ticket(1));
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()),
        Arc::clone(&tickets) as Arc<dyn TicketStore>,
    );
    sealed.wait_open(Duration::from_secs(5)).unwrap();
    let shown = fake.log().tickets[0].clone().expect("a ticket first");
    let control: DeviceControl = serde_json::from_str(&shown).unwrap();
    assert_eq!(control, DeviceControl::Ticket(ticket(1)));
    assert_eq!(tickets.load(&machine, &fake.shared.host), Some(ticket(2)));
}

#[test]
fn a_refused_version_is_tried_once_more_at_one_both_speak() {
    let fake = Fake::start(Script::default());
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_speaks(&[1, 3]),
        Arc::new(MemoryTickets::new()),
    );
    assert_eq!(get(&sealed, "/api/state").unwrap().0, StatusCode::OK);
    assert_eq!(sealed.version(), Some(1));
    assert_eq!(fake.log().offered, [3, 1]);
}

#[test]
fn a_refusal_below_the_floor_fails_with_version() {
    let fake = Fake::start(Script::default());
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key())
            .with_speaks(&[1, 3])
            .with_floor(3),
        Arc::new(MemoryTickets::new()),
    );
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    assert_eq!(reason(&error), SealedError::Version);
    assert_eq!(fake.log().offered, [3]);
}

#[test]
fn another_machine_key_is_not_sent_anything() {
    let fake = Fake::start(Script::default());
    let other = SecretKey::from_bytes(&[8; 32]).public_key();
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_pinned(other),
        Arc::new(MemoryTickets::new()),
    );
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    assert_eq!(reason(&error), SealedError::MachineKey);
    assert_eq!(ended(&sealed).reconnect, Reconnect::Race);
    assert!(fake.log().requests.is_empty());
}

#[test]
fn the_relays_closes_are_typed() {
    let offline = Fake::start(Script {
        relay_close: Some((4503, "reason=offline")),
        ..Script::default()
    });
    let sealed = open(&offline);
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    let close = reason(&error).relay_close().cloned().unwrap();
    assert_eq!(close.known, Some(DeviceCloseCode::Offline));
    assert!(close.fails_route());
    assert_eq!(ended(&sealed).reconnect, Reconnect::Race);

    let limit = Fake::start(Script {
        relay_close: Some((4429, "reason=limit;retry=7")),
        ..Script::default()
    });
    let sealed = open(&limit);
    let error = sealed.wait_open(Duration::from_secs(5)).unwrap_err();
    let close = reason(&error).relay_close().cloned().unwrap();
    assert_eq!(
        (close.known, close.retry()),
        (Some(DeviceCloseCode::Limit), Some(7))
    );
    assert!(!close.fails_route());
    assert_eq!(
        ended(&sealed).reconnect,
        Reconnect::After(Duration::from_secs(7))
    );
}

#[test]
fn a_machine_close_then_the_relays_1000_ends_the_session() {
    let fake = Fake::start(Script::default());
    let sealed = open(&fake);
    assert_eq!(get(&sealed, "/bye").unwrap().0, StatusCode::OK);
    let outcome = ended(&sealed);
    assert_eq!(outcome.reason, SealedError::Machine(CloseCode::GoingAway));
    assert!(matches!(outcome.reconnect, Reconnect::After(wait) if wait <= Duration::from_secs(5)));
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    assert_eq!(reason(&error).machine_close(), Some(CloseCode::GoingAway));
}

#[test]
fn signed_out_answers_as_sign_in_required() {
    let fake = Fake::start(Script::default());
    let sealed = open(&fake);
    assert_eq!(get(&sealed, "/sign-out").unwrap().0, StatusCode::OK);
    let outcome = ended(&sealed);
    assert!(outcome.reason.is_signed_out());
    assert_eq!(outcome.reconnect, Reconnect::SignedOut);
    let (status, _, body) = get(&sealed, "/api/state").unwrap();
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let body: serde_json::Value = serde_json::from_str(&body).unwrap();
    assert_eq!(body["signIn"], true);
}

#[test]
fn busy_is_not_sent_and_comes_back_later() {
    let fake = Fake::start(Script {
        decide: Decide::Refuse(CloseCode::Busy),
        ..Script::default()
    });
    let sealed = open(&fake);
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    assert_eq!(reason(&error), SealedError::Machine(CloseCode::Busy));
    assert!(
        matches!(ended(&sealed).reconnect, Reconnect::Busy(wait) if wait >= Duration::from_secs(1))
    );
    assert!(
        fake.log().requests.is_empty(),
        "early data is dropped unread"
    );
}

#[test]
fn a_forgotten_device_sends_no_token_and_loses_the_route() {
    let fake = Fake::start(Script {
        decide: Decide::Pairing,
        ..Script::default()
    });
    let sealed = open(&fake);
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    assert!(reason(&error).is_forgotten());
    assert_eq!(ended(&sealed).reconnect, Reconnect::Unavailable);
    assert!(fake.log().requests.is_empty());
}

#[test]
fn pairing_with_the_right_code_pins_the_machine_and_keeps_its_ticket() {
    let fake = Fake::start(Script {
        decide: Decide::Pairing,
        codes: vec!["WXYZ-2345", "ABCD-EFGH"],
        ..Script::default()
    });
    let tickets = Arc::new(MemoryTickets::new());
    let sealed = open_with(
        &fake,
        SealedConfig::pairing(static_key()),
        Arc::clone(&tickets) as Arc<dyn TicketStore>,
    );
    let device = PairingDevice {
        install: None,
        name: "A laptop".to_owned(),
        model: "linux".to_owned(),
    };
    let reply: AuthReply = sealed.pair("abcd efgh", &device, timeouts()).unwrap();
    assert!(reply.ok);
    let identity = reply.machine.unwrap();
    assert_eq!(*identity.public_key(), fake.machine_key());
    assert_eq!(sealed.machine_key(), Some(fake.machine_key()));
    let machine = fake.shared.key.machine_id();
    assert_eq!(tickets.load(&machine, &fake.shared.host), Some(ticket(3)));
    assert_eq!(get(&sealed, "/api/state").unwrap().0, StatusCode::OK);
    assert_eq!(sealed.state(), SessionState::Open(AcceptKind::Device));
    let log = fake.log();
    let finish: serde_json::Value = serde_json::from_slice(&log.requests[1].body).unwrap();
    assert_eq!(
        (finish["slot"].as_u64(), finish["name"].as_str()),
        (Some(1), Some("A laptop"))
    );
}

#[test]
fn a_wrong_code_sends_nothing_more() {
    let fake = Fake::start(Script {
        decide: Decide::Pairing,
        codes: vec!["ABCD-EFGH"],
        ..Script::default()
    });
    let sealed = open_with(
        &fake,
        SealedConfig::pairing(static_key()),
        Arc::new(MemoryTickets::new()),
    );
    let error = sealed
        .pair("WXYZ-2345", &PairingDevice::default(), timeouts())
        .unwrap_err();
    assert!(matches!(error, PairError::WrongCode));
    assert_eq!(
        error.to_string(),
        "That code isn't right. Check it, or make a new one."
    );
    assert_eq!(ended(&sealed).reason, SealedError::Closed);
    let log = fake.log();
    assert_eq!(log.finishes, 0);
    assert_eq!(log.requests.len(), 1);
    assert_eq!(log.requests[0].path, PAIR_START);
}

fn short_timers() -> Timers {
    Timers {
        ping_after: Duration::from_millis(100),
        dead_after: Duration::from_millis(300),
        ..Timers::default()
    }
}

#[test]
fn silence_on_an_open_stream_is_pinged() {
    let fake = Fake::start(Script::default());
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_timers(short_timers()),
        Arc::new(MemoryTickets::new()),
    );
    assert_eq!(get(&sealed, "/quiet").unwrap().2, "before after");
    assert!(fake.log().pongs >= 2, "pinged {} times", fake.log().pongs);
    assert_eq!(sealed.state(), SessionState::Open(AcceptKind::Device));
}

#[test]
fn a_connection_silent_after_a_ping_is_dead() {
    let fake = Fake::start(Script::default());
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_timers(short_timers()),
        Arc::new(MemoryTickets::new()),
    );
    let answer = sealed
        .send(request(Method::GET, "/freeze"), timeouts())
        .unwrap();
    let started = Instant::now();
    let mut text = String::new();
    let error = answer.into_body().read_to_string(&mut text).unwrap_err();
    assert!(started.elapsed() < Duration::from_secs(3));
    assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    assert_eq!(SealedError::find(&error), Some(&SealedError::Timeout));
    assert_eq!(ended(&sealed).reason, SealedError::Timeout);
}

#[test]
fn a_drain_or_the_sessions_age_asks_for_a_successor() {
    let fake = Fake::start(Script {
        drain: true,
        ..Script::default()
    });
    let sealed = open(&fake);
    get(&sealed, "/api/state").unwrap();
    assert!(sealed.drain_at().is_some());
    assert!(sealed.wants_successor());

    let fake = Fake::start(Script::default());
    let aged = open_with(
        &fake,
        SealedConfig::device(static_key()).with_timers(Timers {
            successor: Duration::ZERO,
            ..Timers::default()
        }),
        Arc::new(MemoryTickets::new()),
    );
    aged.wait_open(Duration::from_secs(5)).unwrap();
    assert!(aged.wants_successor());
    aged.close_when_idle();
    assert_eq!(ended(&aged).reason, SealedError::Closed);
}

#[test]
fn a_refused_upgrade_fails_the_route() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut socket, _) = listener.accept().unwrap();
        let mut head = [0_u8; 4096];
        let _read = socket.read(&mut head).unwrap();
        io::Write::write_all(
            &mut socket,
            b"HTTP/1.1 404 Not Found\r\nopensecond-relay-error: unknown-path\r\ncontent-length: 0\r\n\r\n",
        )
        .unwrap();
    });
    let machine = SecretKey::from_bytes(&[7; 32]).machine_id();
    let dial = RelayDial::plaintext_loopback(&format!("ws://127.0.0.1:{port}/v1/sealed/{machine}"))
        .unwrap();
    let sealed = Sealed::open(
        dial,
        SealedConfig::device(static_key()),
        Arc::new(MemoryTickets::new()),
    )
    .unwrap();
    let error = get(&sealed, "/api/state").unwrap_err();
    assert_eq!(error.kind(), TransportErrorKind::NotSent);
    let refused = reason(&error);
    assert_eq!(
        refused,
        SealedError::Upgrade {
            status: 404,
            relay_error: Some("unknown-path".to_owned())
        }
    );
    assert!(refused.fails_route());
    assert_eq!(ended(&sealed).reconnect, Reconnect::Race);
}

#[test]
fn noise_ik_handshake_succeeds_with_pinned_static() {
    let fake = Fake::start(Script {
        speaks: vec![1, 2],
        ..Script::default()
    });
    let pinned_static = *fake.shared.static_key.public();
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_pinned_static(pinned_static),
        Arc::new(MemoryTickets::new()),
    );
    assert_eq!(get(&sealed, "/api/state").unwrap().0, StatusCode::OK);
    assert_eq!(sealed.version(), Some(2));
    assert_eq!(
        sealed.machine_static_key().map(|(key, _)| key),
        Some(pinned_static)
    );
    assert_eq!(fake.log().offered, [2]);
}

#[test]
fn noise_ik_falls_back_to_noise_xx_on_v1_peer() {
    let fake = Fake::start(Script {
        speaks: vec![1],
        ..Script::default()
    });
    let pinned_static = *fake.shared.static_key.public();
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_pinned_static(pinned_static),
        Arc::new(MemoryTickets::new()),
    );
    assert_eq!(get(&sealed, "/api/state").unwrap().0, StatusCode::OK);
    assert_eq!(sealed.version(), Some(1));
    assert_eq!(fake.log().offered, [2, 1]);
}

#[test]
fn noise_ik_falls_back_to_noise_xx_when_server_static_key_rotated() {
    let fake = Fake::start(Script {
        speaks: vec![1, 2],
        ..Script::default()
    });
    let fresh_static = *fake.shared.static_key.public();
    let stale_static = [9_u8; 32];
    let sealed = open_with(
        &fake,
        SealedConfig::device(static_key()).with_pinned_static(stale_static),
        Arc::new(MemoryTickets::new()),
    );
    assert_eq!(get(&sealed, "/api/state").unwrap().0, StatusCode::OK);
    assert_eq!(sealed.version(), Some(1));
    assert_eq!(
        sealed.machine_static_key().map(|(key, _)| key),
        Some(fresh_static)
    );
    assert_eq!(fake.log().offered, [2, 1]);
}
