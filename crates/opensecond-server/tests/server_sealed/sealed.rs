//! Serving through the relay, end to end: the server dials a relay (a fake one here, on
//! loopback), which welcomes its uplink and opens a stream per device connection, and a device
//! runs a sealed session on it. The device pairs with CPace in a pairing session, then opens a
//! device session with its key, and requests go inside, token and all; signing it out closes
//! its session and retires its ticket.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "the relay's and the device's sides run in helpers: a failure there fails the test"
)]

use std::fmt::Write as _;
use std::future::poll_fn;
use std::task::Poll;
use std::time::{Duration, SystemTime};

use futures_util::{SinkExt, StreamExt};
use opensecond_api::auth::AuthReply;
use opensecond_api::relay::{Control, Hello, Limits, MarkKind, Welcome};
use opensecond_api::sealed::{PAIR_FINISH, PAIR_START, PairStartAnswer};
use opensecond_core::RoomId;
use opensecond_identity::{Base64Bytes, Host, Nonce, Role, Scheme, SecretKey, UnixMillis};
use opensecond_sealed::pairing::DevicePairing;
use opensecond_sealed::{AcceptKind, CloseCode, Device, DeviceConfig, DeviceEvent, StaticKey};
use opensecond_server::config::RelayUplink;
use opensecond_server::services::pairing::CodeMaker;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::Message;
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};

use crate::common::{Answer, Call, REQUEST_TIMEOUT, TestApp};

fn now() -> UnixMillis {
    UnixMillis::try_from(SystemTime::now()).unwrap()
}

/// What the fake relay saw on the uplink.
#[derive(Debug, PartialEq, Eq)]
enum Seen {
    Mark(MarkKind),
    Retire(usize),
}

/// The fake relay: one uplink, and a way to open device connections on it.
pub(crate) struct Relay {
    open: mpsc::Sender<oneshot::Sender<yamux::Stream>>,
    seen: mpsc::UnboundedReceiver<Seen>,
    port: u16,
}

impl Relay {
    /// Listens on loopback, and runs the relay: the uplink's handshake and yamux (the client),
    /// and device connections at `/v1/sealed/<id>`, each piped onto a stream of the uplink.
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (open, opens) = mpsc::channel(8);
        let (seen_tx, seen) = mpsc::unbounded_channel();
        tokio::spawn(serve_relay(listener, port, open.clone(), opens, seen_tx));
        Self { open, seen, port }
    }

    pub(crate) fn url(&self) -> RelayUplink {
        RelayUplink::parse(&format!("ws://localhost:{}/v1/uplink", self.port)).unwrap()
    }

    /// A device's route to `machine` through this relay.
    pub(crate) fn route(&self, machine: &SecretKey) -> String {
        format!(
            "ws://localhost:{}/v1/sealed/{}",
            self.port,
            machine.machine_id()
        )
    }

    async fn open_stream(&self) -> yamux::Stream {
        let (reply, stream) = oneshot::channel();
        self.open.send(reply).await.unwrap();
        stream.await.unwrap()
    }

    async fn next_seen(&mut self) -> Seen {
        tokio::time::timeout(Duration::from_secs(10), self.seen.recv())
            .await
            .expect("the uplink sends a control message")
            .unwrap()
    }
}

type Socket = tokio_tungstenite::WebSocketStream<tokio::net::TcpStream>;

/// Accepts the relay's connections, telling the uplink from devices by their path.
async fn serve_relay(
    listener: TcpListener,
    port: u16,
    open: mpsc::Sender<oneshot::Sender<yamux::Stream>>,
    opens: mpsc::Receiver<oneshot::Sender<yamux::Stream>>,
    seen: mpsc::UnboundedSender<Seen>,
) {
    let mut opens = Some(opens);
    loop {
        let (tcp, _) = listener.accept().await.unwrap();
        let path = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let at = std::sync::Arc::clone(&path);
        // The callback's error type is tungstenite's own, large as it is.
        #[expect(clippy::result_large_err, reason = "tungstenite's callback type")]
        let callback =
            move |request: &tokio_tungstenite::tungstenite::handshake::server::Request,
                  response| {
                request.uri().path().clone_into(&mut at.lock().unwrap());
                Ok(response)
            };
        let socket = tokio_tungstenite::accept_hdr_async(tcp, callback)
            .await
            .unwrap();
        let path = path.lock().unwrap().clone();
        if path == "/v1/uplink" {
            let opens = opens.take().expect("one uplink");
            tokio::spawn(serve_uplink(socket, port, opens, seen.clone()));
        } else {
            assert!(path.starts_with("/v1/sealed/"), "{path}");
            tokio::spawn(serve_device(socket, open.clone()));
        }
    }
}

/// A device's connection: its ticket (if it shows one) is read, then its bytes go onto a new
/// uplink stream and the stream's back, unread; the stream's end closes it with 1000.
async fn serve_device(mut socket: Socket, open: mpsc::Sender<oneshot::Sender<yamux::Stream>>) {
    let first = socket.next().await;
    let (reply, stream) = oneshot::channel();
    open.send(reply).await.unwrap();
    let mut stream = stream.await.unwrap().compat();
    if let Some(Ok(Message::Binary(bytes))) = first {
        stream.write_all(&bytes).await.unwrap();
        stream.flush().await.unwrap();
    }
    let mut buffer = vec![0_u8; 16 * 1024];
    loop {
        tokio::select! {
            message = socket.next() => match message {
                Some(Ok(Message::Binary(bytes))) => {
                    if stream.write_all(&bytes).await.is_err() {
                        break;
                    }
                    stream.flush().await.unwrap_or(());
                }
                Some(Ok(Message::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => {}
            },
            read = stream.read(&mut buffer) => if let Ok(read @ 1..) = read {
                if socket.send(Message::binary(buffer[..read].to_vec())).await.is_err() {
                    break;
                }
            } else {
                let close = tokio_tungstenite::tungstenite::protocol::CloseFrame {
                    code: 1000.into(),
                    reason: "".into(),
                };
                socket.send(Message::Close(Some(close))).await.unwrap_or(());
                break;
            },
        }
    }
}

async fn serve_uplink(
    mut socket: Socket,
    port: u16,
    mut opens: mpsc::Receiver<oneshot::Sender<yamux::Stream>>,
    seen: mpsc::UnboundedSender<Seen>,
) {
    let hello = Hello {
        version: 1,
        nonce: Nonce::generate().unwrap(),
        time: now(),
    };
    let text = serde_json::to_string(&Control::Hello(hello)).unwrap();
    socket.send(Message::text(text)).await.unwrap();
    let Some(Ok(Message::Text(auth))) = socket.next().await else {
        panic!("an auth");
    };
    let Control::Auth(auth) = serde_json::from_str::<Control>(&auth).unwrap() else {
        panic!("an auth");
    };
    let machine = auth
        .verify("localhost".parse().unwrap(), hello.nonce)
        .expect("the machine signs the relay's nonce and domain");
    let welcome = Welcome {
        url: format!("wss://localhost:{port}/v1/sealed/{machine}"),
        limits: Limits {
            streams: 256,
            window: 262_144,
        },
        ping: 20,
    };
    let text = serde_json::to_string(&Control::Welcome(welcome)).unwrap();
    socket.send(Message::text(text)).await.unwrap();

    let (inner, pump) = tokio::io::duplex(1 << 20);
    let mut connection = yamux::Connection::new(
        inner.compat(),
        yamux::Config::default(),
        yamux::Mode::Client,
    );
    let (mut sink, mut source) = socket.split();
    let (mut pump_read, mut pump_write) = tokio::io::split(pump);
    tokio::spawn(async move {
        loop {
            let opened = poll_fn(|cx| {
                if let Poll::Ready(open) = opens.poll_recv(cx) {
                    return Poll::Ready(open);
                }
                match connection.poll_next_inbound(cx) {
                    Poll::Ready(_) => Poll::Ready(None),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await;
            let Some(reply) = opened else { break };
            let stream = poll_fn(|cx| connection.poll_new_outbound(cx))
                .await
                .unwrap();
            reply.send(stream).unwrap();
        }
    });
    tokio::spawn(async move {
        let mut buffer = vec![0_u8; 16 * 1024];
        while let Ok(read @ 1..) = pump_read.read(&mut buffer).await {
            if sink
                .send(Message::binary(buffer[..read].to_vec()))
                .await
                .is_err()
            {
                break;
            }
        }
    });
    while let Some(Ok(message)) = source.next().await {
        match message {
            Message::Binary(bytes) => pump_write.write_all(&bytes).await.unwrap(),
            Message::Text(text) => match serde_json::from_str::<Control>(&text).unwrap() {
                Control::Mark(mark) => seen.send(Seen::Mark(mark.kind)).unwrap(),
                Control::Retire(retire) => seen.send(Seen::Retire(retire.tickets.len())).unwrap(),
                other => panic!("{other:?}"),
            },
            _ => {}
        }
    }
}

/// A device's sealed session on a stream the relay opened, with yamux inside it.
struct Session {
    open: mpsc::Sender<oneshot::Sender<yamux::Stream>>,
    events: mpsc::UnboundedReceiver<DeviceEvent>,
    handshake_hash: [u8; 32],
}

/// Runs the handshake on `stream` as `identity`, for the machine `machine`, and drives the
/// session (records, and the inner yamux) in tasks; the first event is returned.
async fn session(
    stream: yamux::Stream,
    identity: &SecretKey,
    machine: &SecretKey,
    port: u16,
) -> (Session, DeviceEvent) {
    let config = DeviceConfig {
        static_key: StaticKey::generate(identity, Role::Device, now()).unwrap(),
        machine: machine.machine_id(),
        relay_host: Host::normalize(&format!("localhost:{port}"), Scheme::Http).unwrap(),
        pinned: Some(machine.public_key()),
        version: 1,
    };
    let mut device = Device::new(config, now()).unwrap();
    let mut raw = stream.compat();
    raw.write_all(&device.take_output()).await.unwrap();
    let mut buffer = vec![0_u8; 32 * 1024];
    let first = loop {
        let read = tokio::time::timeout(Duration::from_secs(10), raw.read(&mut buffer))
            .await
            .unwrap()
            .unwrap();
        assert_ne!(read, 0, "the stream ended before accept or close");
        device.receive(&buffer[..read], now()).unwrap();
        raw.write_all(&device.take_output()).await.unwrap();
        if let Some(event) = device.poll_event() {
            break event;
        }
    };
    let handshake_hash = device.handshake_hash().unwrap_or_default();
    let (inner, pump) = tokio::io::duplex(1 << 20);
    let mut connection = yamux::Connection::new(
        inner.compat(),
        yamux::Config::default(),
        yamux::Mode::Client,
    );
    let (open, mut opens) = mpsc::channel::<oneshot::Sender<yamux::Stream>>(8);
    tokio::spawn(async move {
        loop {
            let opened = poll_fn(|cx| {
                if let Poll::Ready(open) = opens.poll_recv(cx) {
                    return Poll::Ready(open);
                }
                match connection.poll_next_inbound(cx) {
                    Poll::Ready(_) => Poll::Ready(None),
                    Poll::Pending => Poll::Pending,
                }
            })
            .await;
            let Some(reply) = opened else { break };
            let stream = poll_fn(|cx| connection.poll_new_outbound(cx))
                .await
                .unwrap();
            reply.send(stream).unwrap();
        }
    });
    let (events_tx, events) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        let (mut pump_read, mut pump_write) = tokio::io::split(pump);
        let mut drained = vec![0_u8; 16 * 1024];
        loop {
            tokio::select! {
                read = raw.read(&mut buffer) => {
                    let Ok(read @ 1..) = read else { break };
                    if device.receive(&buffer[..read], now()).is_err() {
                        break;
                    }
                    while let Some(event) = device.poll_event() {
                        match event {
                            DeviceEvent::Data(bytes) => pump_write.write_all(&bytes).await.unwrap(),
                            other => {
                                events_tx.send(other).unwrap_or(());
                            }
                        }
                    }
                    raw.write_all(&device.take_output()).await.unwrap_or(());
                }
                read = pump_read.read(&mut drained) => {
                    let Ok(read @ 1..) = read else { break };
                    device.send(&drained[..read]).unwrap();
                    raw.write_all(&device.take_output()).await.unwrap_or(());
                }
            }
        }
    });
    (
        Session {
            open,
            events,
            handshake_hash,
        },
        first,
    )
}

impl Session {
    /// One HTTP/1.1 exchange on a new inner stream: the status and the JSON body.
    async fn request(
        &self,
        method: &str,
        path: &str,
        token: Option<&str>,
        body: Option<&Value>,
    ) -> (u16, Value) {
        let (reply, stream) = oneshot::channel();
        self.open.send(reply).await.unwrap();
        let mut stream = stream.await.unwrap().compat();
        let body = body.map_or_else(String::new, Value::to_string);
        let mut head =
            format!("{method} {path} HTTP/1.1\r\nHost: machine\r\nConnection: close\r\n");
        if let Some(token) = token {
            write!(head, "Authorization: Bearer {token}\r\n").unwrap();
        }
        if !body.is_empty() {
            write!(
                head,
                "Content-Type: application/json\r\nContent-Length: {}\r\n",
                body.len()
            )
            .unwrap();
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body.as_bytes()).await.unwrap();
        let mut answer = Vec::new();
        tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer))
            .await
            .expect("the machine answers")
            .unwrap();
        let text = String::from_utf8(answer).unwrap();
        let status: u16 = text[9..12].parse().unwrap();
        let body = text.split_once("\r\n\r\n").map_or("", |(_, body)| body);
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    async fn next_event(&mut self) -> DeviceEvent {
        tokio::time::timeout(Duration::from_secs(10), self.events.recv())
            .await
            .expect("an event")
            .expect("the session's events")
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "one device's whole story through the relay, in order"
)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_pairs_through_the_relay_and_its_sessions_follow_its_row() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let mut relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();

    // No code outstanding: an unknown key gets not-paired, and no mark.
    let (_, first) = session(relay.open_stream().await, &identity, &machine, relay.port).await;
    let DeviceEvent::Closed(close) = first else {
        panic!("{first:?}")
    };
    assert_eq!(close.code, CloseCode::NotPaired);

    // With a code: a pairing session, marked pairing.
    let code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let (pairing, first) =
        session(relay.open_stream().await, &identity, &machine, relay.port).await;
    assert!(
        matches!(
            first,
            DeviceEvent::Accepted {
                kind: AcceptKind::Pairing,
                ticket: None
            }
        ),
        "{first:?}"
    );
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Pairing));
    let (status, _) = pairing.request("GET", "/api/state", None, None).await;
    assert_eq!(
        status, 401,
        "a pairing session reaches only pairing's routes"
    );
    let (attempt, shares) = DevicePairing::start(
        &machine.machine_id(),
        pairing.handshake_hash,
        &code.code.to_string(),
    )
    .unwrap();
    let shares: Vec<_> = shares
        .iter()
        .map(|share| Base64Bytes::new(*share))
        .collect();
    let (status, answer) = pairing
        .request("POST", PAIR_START, None, Some(&json!({"shares": shares})))
        .await;
    assert_eq!(status, 200, "{answer}");
    let answer: PairStartAnswer = serde_json::from_value(answer).unwrap();
    let (slot, confirm) = attempt
        .finish(
            &answer.shares.map(Base64Bytes::into_bytes),
            &answer.confirms.map(Base64Bytes::into_bytes),
        )
        .unwrap();
    let finish = json!({"slot": slot, "confirm": Base64Bytes::new(confirm), "install": "zr-sealed-test", "name": "Through the relay", "model": "linux"});
    let (status, reply) = pairing
        .request("POST", PAIR_FINISH, None, Some(&finish))
        .await;
    assert_eq!(status, 200, "{reply}");
    let reply: AuthReply = serde_json::from_value(reply).unwrap();
    assert!(
        reply.ticket.is_some(),
        "a sealed pairing's answer carries the first ticket"
    );
    assert_eq!(reply.machine.unwrap().public_key(), &machine.public_key());
    assert_eq!(
        relay.next_seen().await,
        Seen::Mark(MarkKind::Device),
        "marked device once paired"
    );
    let access = reply.access.unwrap();
    let (status, state) = pairing
        .request(
            "GET",
            "/api/auth/status",
            Some(access.expose_secret()),
            None,
        )
        .await;
    assert_eq!(status, 200, "the paired session is the new row's: {state}");

    // A new session with the same key: a device session, with a new ticket; the old retires.
    let (mut device, first) =
        session(relay.open_stream().await, &identity, &machine, relay.port).await;
    let DeviceEvent::Accepted {
        kind: AcceptKind::Device,
        ticket: Some(_),
    } = first
    else {
        panic!("{first:?}");
    };
    assert_eq!(
        relay.next_seen().await,
        Seen::Retire(1),
        "the first ticket is retired"
    );
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Device));
    let (status, probe) = device
        .request(
            "GET",
            &format!(
                "/api/connect/probe?nonce={}&kind=relay",
                Nonce::generate().unwrap()
            ),
            None,
            None,
        )
        .await;
    assert_eq!(
        (status, probe["via"].as_str()),
        (200, Some("relayed")),
        "{probe}"
    );
    let other = app.sign_in().await;
    let (status, _) = device
        .request(
            "GET",
            "/api/auth/status",
            Some(other.tokens.access.as_str()),
            None,
        )
        .await;
    assert_eq!(status, 401, "another row's token gets 401 in this session");

    // Signing the row out closes its session with signed-out, and retires its ticket.
    app.state
        .auth()
        .sign_out(
            reply
                .device
                .map(|id| opensecond_core::DeviceId::new(id.get()))
                .unwrap(),
        )
        .await
        .unwrap();
    let DeviceEvent::Closed(close) = device.next_event().await else {
        panic!("a close")
    };
    assert_eq!(close.code, CloseCode::SignedOut);
    assert_eq!(relay.next_seen().await, Seen::Retire(1));
    for task in tasks {
        task.abort();
    }
}

/// Sends `call` through the app as a request of the pairing session `peer`.
async fn in_session(
    app: &TestApp,
    peer: &opensecond_server::sealed::SealedPeer,
    call: Call,
) -> Answer {
    let mut request = call.request();
    request.extensions_mut().insert(peer.clone());
    Answer::read(app.send(request).await).await
}

fn start_body(shares: &[[u8; 32]; 4]) -> Value {
    let shares: Vec<_> = shares
        .iter()
        .map(|share| Base64Bytes::new(*share))
        .collect();
    json!({ "shares": shares })
}

#[tokio::test]
pub(crate) async fn a_sealed_pairing_pairs_through_its_two_routes() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let device = SecretKey::generate().unwrap();
    let hash = [9; 32];
    let peer = opensecond_server::sealed::SealedPeer::detached(device.public_key(), hash);
    let (attempt, shares) =
        DevicePairing::start(&machine.machine_id(), hash, &code.code.to_string()).unwrap();
    let answer = in_session(
        &app,
        &peer,
        Call::post(PAIR_START).json(&start_body(&shares)),
    )
    .await;
    assert_eq!(answer.status.as_u16(), 200, "{}", answer.json());
    let answer: PairStartAnswer = answer.read_as();
    let (slot, confirm) = attempt
        .finish(
            &answer.shares.map(Base64Bytes::into_bytes),
            &answer.confirms.map(Base64Bytes::into_bytes),
        )
        .unwrap();
    let finish =
        json!({"slot": slot, "confirm": Base64Bytes::new(confirm), "name": "Through the relay"});
    let reply = in_session(&app, &peer, Call::post(PAIR_FINISH).json(&finish)).await;
    assert_eq!(reply.status.as_u16(), 200, "{}", reply.json());
    let reply: AuthReply = reply.read_as();
    assert_eq!(reply.machine.unwrap().public_key(), &machine.public_key());
    let row = app
        .state
        .sealed()
        .keys()
        .find(device.public_key().as_bytes(), app.clock_now())
        .await
        .unwrap();
    assert_eq!(
        row.map(opensecond_core::DeviceId::get),
        reply.device.map(opensecond_api::ids::DeviceId::get),
        "the session's key is on the new row"
    );
}

#[tokio::test]
pub(crate) async fn sealed_pairing_refuses_what_breaks_its_rules() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let device = SecretKey::generate().unwrap();
    // Outside a pairing session.
    let outside = Answer::read(
        app.send(Call::post(PAIR_START).json(&json!({})).request())
            .await,
    )
    .await;
    assert_eq!(outside.status.as_u16(), 401);
    // Three shares, not four.
    let peer = opensecond_server::sealed::SealedPeer::detached(device.public_key(), [1; 32]);
    let three = json!({"shares": [Base64Bytes::new([1; 32]), Base64Bytes::new([1; 32]), Base64Bytes::new([1; 32])]});
    let answer = in_session(&app, &peer, Call::post(PAIR_START).json(&three)).await;
    assert_eq!(answer.status.as_u16(), 400);
    assert_eq!(answer.json()["error"], "Pairing failed. Try again.");
    // A finish with no start.
    let fresh = opensecond_server::sealed::SealedPeer::detached(device.public_key(), [2; 32]);
    let finish = json!({"slot": 0, "confirm": Base64Bytes::new([0; 32])});
    let answer = in_session(&app, &fresh, Call::post(PAIR_FINISH).json(&finish)).await;
    assert_eq!(answer.status.as_u16(), 400);
    // A tag that doesn't verify.
    let peer = opensecond_server::sealed::SealedPeer::detached(device.public_key(), [3; 32]);
    let (_, shares) =
        DevicePairing::start(&machine.machine_id(), [3; 32], &code.code.to_string()).unwrap();
    let answer = in_session(
        &app,
        &peer,
        Call::post(PAIR_START).json(&start_body(&shares)),
    )
    .await;
    assert_eq!(answer.status.as_u16(), 200);
    let answer = in_session(&app, &peer, Call::post(PAIR_FINISH).json(&finish)).await;
    assert_eq!(answer.status.as_u16(), 401);
    assert_eq!(
        answer.json()["error"],
        "That code isn't right. Check it, or make a new one."
    );
}

#[tokio::test]
pub(crate) async fn sealed_pairing_counts_on_the_wrong_code_brake() {
    let app = TestApp::with_machine().await;
    let device = SecretKey::generate().unwrap();
    let mut statuses = Vec::new();
    for attempt in 0..6_u8 {
        let peer =
            opensecond_server::sealed::SealedPeer::detached(device.public_key(), [attempt; 32]);
        let shares = [[0; 32]; 4];
        let answer = in_session(
            &app,
            &peer,
            Call::post(PAIR_START).json(&start_body(&shares)),
        )
        .await;
        statuses.push(answer.status.as_u16());
    }
    assert_eq!(
        statuses,
        [400, 400, 400, 400, 400, 429],
        "each start counts from its start"
    );
}

/// The real client, end to end: it pairs through the relay in a pairing session with the code,
/// then reaches the machine as a paired device on the relay route, as the race's dialer opens
/// it, and a request with its token is answered inside the session.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_client_pairs_and_is_served_through_the_relay() {
    use opensecond_api::connect::RouteKind;
    use opensecond_client::routes::{
        KnownRoute, RelayDialer, RelayTrust, RouteDialer, RouteSource,
    };
    use opensecond_client::transport::http::{HeaderValue, Method, header};
    use opensecond_client::transport::sealed::{MemoryTickets, PairingDevice, SealedConfig};
    use opensecond_client::transport::{RelayDial, Request, Sealed, Timeouts, Transport};

    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    // More than the size a body is gzipped from.
    app.state
        .talk()
        .talk(RoomId::MAIN, "The same words again. ".repeat(1_500), None)
        .await
        .unwrap();
    app.settle().await;
    let relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let route = relay.route(&machine);
    let pinned = machine.public_key();
    let (status, tickets_kept, zipped) = tokio::task::spawn_blocking(move || {
        let identity = SecretKey::generate().unwrap();
        let tickets = std::sync::Arc::new(MemoryTickets::new());
        let static_key = StaticKey::generate(&identity, Role::Device, now()).unwrap();
        let pairing = Sealed::open(
            RelayDial::plaintext_loopback(&route).unwrap(),
            SealedConfig::pairing(static_key).with_pinned(pinned),
            tickets.clone(),
        )
        .unwrap();
        let device = PairingDevice {
            install: None,
            name: "Through the relay".to_owned(),
            model: "linux".to_owned(),
        };
        let reply = pairing
            .pair(&code.code.to_string(), &device, Timeouts::default())
            .unwrap();
        let access = reply.access.unwrap();
        let dialer = RelayDialer::new(
            identity,
            pinned,
            tickets.clone(),
            RelayTrust::PlaintextLoopback,
        );
        let known = KnownRoute::new(RouteKind::Relay, route, RouteSource::Link);
        let transport = dialer
            .check(&known, std::time::Instant::now() + Duration::from_secs(10))
            .unwrap();
        let bearer = HeaderValue::from_str(&format!("Bearer {}", access.expose_secret())).unwrap();
        let request = Request::new(Method::GET, "/api/auth/status".parse().unwrap())
            .with_header(header::AUTHORIZATION, bearer.clone());
        let mut answer = transport.send(request, Timeouts::default()).unwrap();
        let mut body = String::new();
        std::io::Read::read_to_string(answer.body_mut(), &mut body).unwrap();
        let request = Request::new(Method::GET, "/api/state".parse().unwrap())
            .with_header(header::AUTHORIZATION, bearer)
            .with_header(header::ACCEPT_ENCODING, HeaderValue::from_static("gzip"));
        let state = transport.send(request, Timeouts::default()).unwrap();
        let zipped = state.headers().get(header::CONTENT_ENCODING).cloned();
        (answer.status().as_u16(), !body.is_empty(), zipped)
    })
    .await
    .unwrap();
    assert_eq!(status, 200, "the paired device is served through the relay");
    assert!(tickets_kept);
    assert_eq!(
        zipped.unwrap(),
        "gzip",
        "a big answer is gzipped inside the sealed session, for a client that takes it"
    );
    for task in tasks {
        task.abort();
    }
}

/// Encodes a single yamux v0 `SYN` Data frame on `stream_id` carrying `http_request`.
fn yamux_syn_data_frame(stream_id: u32, http_request: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + http_request.len());
    out.push(0); // version
    out.push(0); // type = Data
    out.extend_from_slice(&1_u16.to_be_bytes()); // flags = SYN
    out.extend_from_slice(&stream_id.to_be_bytes());
    out.extend_from_slice(&u32::try_from(http_request.len()).unwrap().to_be_bytes());
    out.extend_from_slice(http_request);
    out
}

/// Extracts the HTTP status code from raw HTTP/1.x response bytes.
fn parse_http_status(raw: &[u8]) -> Option<u16> {
    let line_end = raw.windows(2).position(|w| w == b"\r\n")?;
    let line = std::str::from_utf8(&raw[..line_end]).ok()?;
    let code = line.split_whitespace().nth(1)?;
    code.parse().ok()
}

/// Parses concatenated yamux frames from server -> client and extracts the HTTP status code from
/// `target_stream_id`'s response payload, once available.
fn extract_stream_http_status(bytes: &[u8], target_stream_id: u32) -> Option<u16> {
    let mut offset = 0;
    let mut stream_data = Vec::new();
    while offset + 12 <= bytes.len() {
        let frame_type = bytes[offset + 1];
        let stream_id = u32::from_be_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]);
        let length = u32::from_be_bytes([
            bytes[offset + 8],
            bytes[offset + 9],
            bytes[offset + 10],
            bytes[offset + 11],
        ]);
        offset += 12;
        if frame_type == 0 {
            let len = usize::try_from(length).ok()?;
            if offset + len > bytes.len() {
                return None;
            }
            if stream_id == target_stream_id {
                stream_data.extend_from_slice(&bytes[offset..offset + len]);
            }
            offset += len;
        }
    }
    parse_http_status(&stream_data)
}

/// Pairs `identity` through `relay` using `Noise_XX` and returns its bearer access token and row.
async fn pair_device_via_relay_with_id(
    app: &TestApp,
    relay: &Relay,
    machine: &SecretKey,
    identity: &SecretKey,
) -> (String, opensecond_core::DeviceId) {
    let code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let stream = relay.open_stream().await;
    let (sess, first) = session(stream, identity, machine, relay.port).await;
    assert!(matches!(
        first,
        DeviceEvent::Accepted {
            kind: AcceptKind::Pairing,
            ..
        }
    ));
    let (pairing, shares) = DevicePairing::start(
        &machine.machine_id(),
        sess.handshake_hash,
        &code.code.to_string(),
    )
    .unwrap();
    let start_reply = send_http(&sess, "POST", PAIR_START, None, Some(&start_body(&shares))).await;
    let start: PairStartAnswer = serde_json::from_str(&start_reply.1).unwrap();
    let m_shares: [_; 4] = start.shares.map(|share| *share.as_bytes());
    let m_confirms: [_; 4] = start.confirms.map(|confirm| *confirm.as_bytes());
    let (slot, confirm) = pairing.finish(&m_shares, &m_confirms).unwrap();
    let finish_body = json!({
        "slot": slot,
        "confirm": Base64Bytes::new(confirm),
        "name": "IK test device",
        "model": "linux"
    });
    let finish_reply = send_http(&sess, "POST", PAIR_FINISH, None, Some(&finish_body)).await;
    assert_eq!(finish_reply.0, 200, "{}", finish_reply.1);
    let auth: AuthReply = serde_json::from_str(&finish_reply.1).unwrap();
    let row = opensecond_core::DeviceId::new(auth.device.unwrap().get());
    (auth.access.unwrap().expose_secret().to_owned(), row)
}

/// Pairs `identity` through `relay` using `Noise_XX` and returns its bearer access token.
async fn pair_device_via_relay(
    app: &TestApp,
    relay: &Relay,
    machine: &SecretKey,
    identity: &SecretKey,
) -> String {
    pair_device_via_relay_with_id(app, relay, machine, identity)
        .await
        .0
}

/// Sends a single HTTP/1.1 request on a fresh yamux stream of `sess`, returning `(status, body)`.
async fn send_http(
    sess: &Session,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
) -> (u16, String) {
    let (tx, rx) = oneshot::channel();
    sess.open.send(tx).await.unwrap();
    let mut stream = rx.await.unwrap().compat();
    let payload = body.map_or_default(|v| serde_json::to_vec(v).unwrap());
    let mut req = format!("{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n");
    if let Some(token) = bearer {
        write!(req, "Authorization: Bearer {token}\r\n").unwrap();
    }
    if body.is_some() {
        write!(
            req,
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            payload.len()
        )
        .unwrap();
    }
    req.push_str("\r\n");
    stream.write_all(req.as_bytes()).await.unwrap();
    if !payload.is_empty() {
        stream.write_all(&payload).await.unwrap();
    }
    stream.flush().await.unwrap();
    let mut resp = Vec::new();
    stream.read_to_end(&mut resp).await.unwrap();
    let status = parse_http_status(&resp).expect("valid HTTP status line");
    let body_start = resp
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map_or(resp.len(), |idx| idx + 4);
    (
        status,
        String::from_utf8_lossy(&resp[body_start..]).into_owned(),
    )
}

fn make_ik_device(
    identity: &SecretKey,
    machine: &SecretKey,
    port: u16,
    remote_static: [u8; 32],
    early_data: Vec<u8>,
    at: UnixMillis,
) -> Device {
    Device::new_ik(
        opensecond_sealed::IkDeviceConfig {
            base: DeviceConfig {
                static_key: StaticKey::generate(identity, Role::Device, at).unwrap(),
                machine: machine.machine_id(),
                relay_host: Host::normalize(&format!("localhost:{port}"), Scheme::Http).unwrap(),
                pinned: Some(machine.public_key()),
                version: opensecond_sealed::preamble::VERSION_IK,
            },
            remote_static,
            early_data,
        },
        at,
    )
    .unwrap()
}

/// Drives one `Noise_IK` flight-1 wire buffer on a fresh relay stream and returns `(status, device)`
/// for early-data yamux stream 1 (or `None` if cut before returning a status).
async fn run_ik_flight1(relay: &Relay, flight1: &[u8], device: &mut Device) -> Option<u16> {
    let mut raw = relay.open_stream().await.compat();
    raw.write_all(flight1).await.unwrap();
    raw.flush().await.unwrap();
    let mut buffer = vec![0_u8; 32 * 1024];
    let mut accepted = false;
    let mut inner_bytes = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let read = tokio::select! {
            res = raw.read(&mut buffer) => res,
            () = tokio::time::sleep_until(deadline) => return None,
        };
        let Ok(read @ 1..) = read else {
            return None;
        };
        device.receive(&buffer[..read], now()).ok()?;
        while let Some(event) = device.poll_event() {
            match event {
                DeviceEvent::Accepted {
                    kind: AcceptKind::Device,
                    ..
                } => accepted = true,
                DeviceEvent::Data(bytes) => inner_bytes.extend_from_slice(&bytes),
                DeviceEvent::Closed(_) => return None,
                _ => {}
            }
        }
        if accepted && let Some(status) = extract_stream_http_status(&inner_bytes, 1) {
            return Some(status);
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_allows_idempotent_reads_in_flight_one() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let mut relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let access = pair_device_via_relay(&app, &relay, &machine, &identity).await;
    let machine_static = app.state.sealed().static_key_public().unwrap();
    let early_req = format!(
        "GET /api/state HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {access}\r\nConnection: close\r\n\r\n"
    );
    let early_yamux = yamux_syn_data_frame(1, early_req.as_bytes());
    let mut device = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        early_yamux,
        now(),
    );
    let flight1 = device.take_output();
    let status = run_ik_flight1(&relay, &flight1, &mut device).await;
    assert_eq!(
        status,
        Some(200),
        "allowlisted 0-RTT GET /api/state succeeds in flight 1"
    );
    assert!(matches!(relay.next_seen().await, Seen::Mark(_)));
    for task in tasks {
        task.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_rejects_replayed_flight_one_without_admitting() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let _access = pair_device_via_relay(&app, &relay, &machine, &identity).await;
    let machine_static = app.state.sealed().static_key_public().unwrap();

    // First flight 1 WITH early data is accepted and answered (without consuming `device`, so we
    // can feed flight 2 of the replayed stream to `device` and decode the HTTP 425 response).
    let early_req = b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let early_yamux = yamux_syn_data_frame(1, early_req);
    let mut early_dev = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        early_yamux,
        now(),
    );
    let early_flight1 = early_dev.take_output();
    let mut raw_early_first = relay.open_stream().await.compat();
    raw_early_first.write_all(&early_flight1).await.unwrap();
    raw_early_first.flush().await.unwrap();
    let mut buf = [0_u8; 4096];
    let first_early_read =
        tokio::time::timeout(Duration::from_secs(5), raw_early_first.read(&mut buf))
            .await
            .expect("first early-data flight 1 answered")
            .unwrap();
    assert!(first_early_read > 0);
    // Exact replay of flight 1 with early data returns HTTP 425 Too Early.
    assert_eq!(
        run_ik_flight1(&relay, &early_flight1, &mut early_dev).await,
        Some(425),
        "replayed Noise_IK flight 1 with early data must return 425 Too Early"
    );

    // First empty flight 1 is accepted.
    let mut empty_dev = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        Vec::new(),
        now(),
    );
    let empty_flight1 = empty_dev.take_output();
    let mut raw_first = relay.open_stream().await.compat();
    raw_first.write_all(&empty_flight1).await.unwrap();
    raw_first.flush().await.unwrap();
    let first_read = tokio::time::timeout(Duration::from_secs(5), raw_first.read(&mut buf))
        .await
        .expect("first flight 1 answered")
        .unwrap();
    assert!(
        first_read > 0,
        "first valid Noise_IK flight 1 receives flight 2"
    );

    // Replayed identical empty flight 1 bytes are cut immediately without admitting.
    let mut raw_replay = relay.open_stream().await.compat();
    raw_replay.write_all(&empty_flight1).await.unwrap();
    raw_replay.flush().await.unwrap();
    let replay_read = tokio::time::timeout(Duration::from_secs(2), raw_replay.read(&mut buf))
        .await
        .expect("replayed flight 1 closes promptly")
        .unwrap_or(0);
    assert_eq!(
        replay_read, 0,
        "replayed Noise_IK flight 1 must be cut without admitting"
    );

    for task in tasks {
        task.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_rejects_out_of_window_timestamp_with_425() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let _access = pair_device_via_relay(&app, &relay, &machine, &identity).await;
    let machine_static = app.state.sealed().static_key_public().unwrap();
    let early_req = b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n";
    let early_yamux = yamux_syn_data_frame(1, early_req);

    // 120 seconds in the past (outside 30 s window).
    let past = UnixMillis::new(now().get() - 120_000).unwrap();
    let mut past_dev = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        early_yamux.clone(),
        past,
    );
    let past_flight1 = past_dev.take_output();
    assert_eq!(
        run_ik_flight1(&relay, &past_flight1, &mut past_dev).await,
        Some(425),
        "expired timestamp in 0-RTT early data must return 425 Too Early"
    );

    // 120 seconds in the future (outside 10 s window).
    let future = UnixMillis::new(now().get() + 120_000).unwrap();
    let mut future_dev = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        early_yamux,
        future,
    );
    let future_flight1 = future_dev.take_output();
    assert_eq!(
        run_ik_flight1(&relay, &future_flight1, &mut future_dev).await,
        Some(425),
        "future timestamp in 0-RTT early data must return 425 Too Early"
    );

    for task in tasks {
        task.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_rejects_mutating_post_api_talk_with_425_and_never_executes() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let access = pair_device_via_relay(&app, &relay, &machine, &identity).await;
    let machine_static = app.state.sealed().static_key_public().unwrap();

    let before = app
        .state
        .history()
        .page(
            RoomId::MAIN,
            opensecond_core::message::HistoryQuery::default(),
        )
        .await
        .unwrap()
        .chat
        .len();

    let talk_body = serde_json::to_vec(&json!({
        "room": RoomId::MAIN.get(),
        "text": "must not execute in 0-rtt"
    }))
    .unwrap();
    let talk_req = format!(
        "POST /api/talk HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {access}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        talk_body.len(),
        std::str::from_utf8(&talk_body).unwrap()
    );
    let early_yamux = yamux_syn_data_frame(1, talk_req.as_bytes());
    let mut device = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        early_yamux,
        now(),
    );
    let flight1 = device.take_output();
    let status = run_ik_flight1(&relay, &flight1, &mut device).await;
    assert_eq!(
        status,
        Some(425),
        "mutating POST /api/talk in 0-RTT must be rejected with 425"
    );

    app.settle().await;
    let after = app
        .state
        .history()
        .page(
            RoomId::MAIN,
            opensecond_core::message::HistoryQuery::default(),
        )
        .await
        .unwrap()
        .chat
        .len();
    assert_eq!(
        after, before,
        "rejected 0-RTT POST /api/talk must never execute"
    );

    for task in tasks {
        task.abort();
    }
}

/// Sends a `Noise_IK` flight 1 on a fresh relay stream and waits until the server replies with
/// `accept` and an HTTP status on stream 1, keeping the stream open and returning the ticket.
async fn run_ik_flight1_kept_open(
    relay: &Relay,
    flight1: &[u8],
    device: &mut Device,
) -> (
    tokio_util::compat::Compat<yamux::Stream>,
    Option<opensecond_sealed::Ticket>,
    u16,
    Vec<u8>,
) {
    let mut raw = relay.open_stream().await.compat();
    raw.write_all(flight1).await.unwrap();
    raw.flush().await.unwrap();
    let mut buffer = vec![0_u8; 32 * 1024];
    let mut accepted = false;
    let mut ticket = None;
    let mut inner_bytes = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let read = tokio::select! {
            res = raw.read(&mut buffer) => res.unwrap(),
            () = tokio::time::sleep_until(deadline) => panic!("timed out waiting for 0-RTT reply"),
        };
        assert_ne!(read, 0, "stream closed before returning status");
        device.receive(&buffer[..read], now()).unwrap();
        while let Some(event) = device.poll_event() {
            match event {
                DeviceEvent::Accepted {
                    kind: AcceptKind::Device,
                    ticket: received_ticket,
                } => {
                    accepted = true;
                    ticket = received_ticket;
                }
                DeviceEvent::Data(bytes) => inner_bytes.extend_from_slice(&bytes),
                other => panic!("unexpected event during 0-RTT flight 1: {other:?}"),
            }
        }
        if accepted && let Some(status) = extract_stream_http_status(&inner_bytes, 1) {
            return (raw, ticket, status, inner_bytes);
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "end-to-end replay flood verifying 425s, unchanged ticket, and open genuine session"
)]
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_replay_flood_preserves_ticket_and_device_slots() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let mut relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let (access, row) = pair_device_via_relay_with_id(&app, &relay, &machine, &identity).await;
    // Drain the pairing session's marks (Pairing, then Device after PAIR_FINISH).
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Pairing));
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Device));

    let machine_static = app.state.sealed().static_key_public().unwrap();
    let at = now();
    let device_static = StaticKey::generate(&identity, Role::Device, at).unwrap();
    let fixed_ephemeral = [0x42_u8; 32];
    let early_req = format!(
        "GET /api/state HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {access}\r\nConnection: close\r\n\r\n"
    );
    let early_yamux = yamux_syn_data_frame(1, early_req.as_bytes());
    let relay_port = relay.port;
    let make_captured = || {
        Device::new_ik_with_ephemeral(
            opensecond_sealed::IkDeviceConfig {
                base: DeviceConfig {
                    static_key: device_static.clone(),
                    machine: machine.machine_id(),
                    relay_host: Host::normalize(&format!("localhost:{relay_port}"), Scheme::Http)
                        .unwrap(),
                    pinned: Some(machine.public_key()),
                    version: opensecond_sealed::preamble::VERSION_IK,
                },
                remote_static: machine_static,
                early_data: early_yamux.clone(),
            },
            at,
            fixed_ephemeral,
        )
        .unwrap()
    };

    // Initial legitimate Flight 1 issues the device's live relay ticket and executes GET /api/state.
    let mut initial_dev = make_captured();
    let captured_flight1 = initial_dev.take_output();
    let (_initial_raw, live_ticket, initial_status, _) =
        run_ik_flight1_kept_open(&relay, &captured_flight1, &mut initial_dev).await;
    let live_ticket = live_ticket.expect("initial flight 1 issues a live relay ticket");
    assert_eq!(initial_status, 200);
    // Drain the initial session's expected Retire(1) (pairing ticket replaced) and Mark(Device).
    let mut initial_seen = [relay.next_seen().await, relay.next_seen().await];
    initial_seen.sort_by_key(|seen| match seen {
        Seen::Retire(_) => 0,
        Seen::Mark(_) => 1,
    });
    assert_eq!(
        initial_seen,
        [Seen::Retire(1), Seen::Mark(MarkKind::Device)]
    );

    // Replay the exact captured Flight 1 packet PER_ROW + 2 (6) times, holding all 6 streams open.
    let mut held_replays = Vec::new();
    for _ in 0..6 {
        let mut replay_dev = make_captured();
        let replay_flight1 = replay_dev.take_output();
        assert_eq!(replay_flight1, captured_flight1);
        let (replay_raw, replay_ticket, status, _) =
            run_ik_flight1_kept_open(&relay, &replay_flight1, &mut replay_dev).await;
        assert_eq!(status, 425, "every replay must get 425 Too Early");
        assert!(
            replay_ticket.is_none(),
            "replayed flight 1 must not issue or rotate a relay ticket"
        );
        held_replays.push((replay_raw, replay_dev));
    }

    // (b) Existing ticket is untouched and never retired via Retirer.
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        relay.seen.try_recv().is_err(),
        "replays must emit zero Retire and zero Mark uplink messages"
    );
    let live_id = *live_ticket.id.as_bytes();
    let mut probe = live_id;
    probe[0] ^= 0xff;
    assert_eq!(
        app.state
            .sealed()
            .keys()
            .issue_ticket(row, probe)
            .await
            .unwrap(),
        Some(live_id),
        "live relay ticket in DeviceKeyStore must remain unchanged after replay flood"
    );
    app.state
        .sealed()
        .keys()
        .issue_ticket(row, live_id)
        .await
        .unwrap();

    // (c) While all 6 replay streams remain open, a genuine session still opens without Busy.
    let (genuine, first) =
        session(relay.open_stream().await, &identity, &machine, relay.port).await;
    assert!(
        matches!(
            first,
            DeviceEvent::Accepted {
                kind: AcceptKind::Device,
                ticket: Some(_),
            }
        ),
        "genuine session must not hit PER_ROW exhaustion: {first:?}"
    );
    let (status, _) = genuine
        .request("GET", "/api/auth/status", Some(&access), None)
        .await;
    assert_eq!(status, 200);

    drop(held_replays);
    for task in tasks {
        task.abort();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn noise_ik_0rtt_clock_skew_retries_at_1rtt_and_unpaired_gets_not_paired() {
    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&crate::common::MACHINE_SEED);
    let mut relay = Relay::start().await;
    let tasks =
        opensecond_server::sealed::start(&app.state, &relay.url(), None, REQUEST_TIMEOUT).unwrap();
    let identity = SecretKey::generate().unwrap();
    let access = pair_device_via_relay(&app, &relay, &machine, &identity).await;
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Pairing));
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Device));
    let machine_static = app.state.sealed().static_key_public().unwrap();

    // Clock-skewed paired client gets 425 on early stream 1 without a ticket, then succeeds on
    // stream 3 at 1-RTT on the same session and triggers lazy admission + Mark(Device).
    let req = format!(
        "GET /api/state HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {access}\r\nConnection: close\r\n\r\n"
    );
    let past = UnixMillis::new(now().get() - 120_000).unwrap();
    let mut skewed_dev = make_ik_device(
        &identity,
        &machine,
        relay.port,
        machine_static,
        yamux_syn_data_frame(1, req.as_bytes()),
        past,
    );
    let flight1 = skewed_dev.take_output();
    let (mut raw, ticket, status1, mut inner_bytes) =
        run_ik_flight1_kept_open(&relay, &flight1, &mut skewed_dev).await;
    assert_eq!(status1, 425);
    assert!(ticket.is_none());

    skewed_dev
        .send(&yamux_syn_data_frame(3, req.as_bytes()))
        .unwrap();
    raw.write_all(&skewed_dev.take_output()).await.unwrap();
    raw.flush().await.unwrap();
    let mut buf = vec![0_u8; 32 * 1024];
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let status3 = loop {
        let read = tokio::select! {
            res = raw.read(&mut buf) => res.unwrap(),
            () = tokio::time::sleep_until(deadline) => panic!("timed out waiting for 1-RTT retry"),
        };
        assert_ne!(read, 0, "stream closed during 1-RTT retry");
        skewed_dev.receive(&buf[..read], now()).unwrap();
        while let Some(event) = skewed_dev.poll_event() {
            if let DeviceEvent::Data(bytes) = event {
                inner_bytes.extend_from_slice(&bytes);
            }
        }
        if let Some(status) = extract_stream_http_status(&inner_bytes, 3) {
            break status;
        }
    };
    assert_eq!(status3, 200);
    assert_eq!(relay.next_seen().await, Seen::Mark(MarkKind::Device));

    // Unpaired device key with a pairing code outstanding still receives NotPaired (never 425).
    let _code = app
        .state
        .pairing()
        .new_code(CodeMaker::CommandLine)
        .await
        .unwrap();
    let unknown = SecretKey::generate().unwrap();
    let mut unknown_dev = make_ik_device(
        &unknown,
        &machine,
        relay.port,
        machine_static,
        yamux_syn_data_frame(
            1,
            b"GET /api/health HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n",
        ),
        past,
    );
    let unknown_flight1 = unknown_dev.take_output();
    let mut unknown_raw = relay.open_stream().await.compat();
    unknown_raw.write_all(&unknown_flight1).await.unwrap();
    unknown_raw.flush().await.unwrap();
    let close = loop {
        let read = tokio::select! {
            res = unknown_raw.read(&mut buf) => res.unwrap(),
            () = tokio::time::sleep(Duration::from_secs(5)) => panic!("timed out waiting for close"),
        };
        assert_ne!(read, 0, "stream closed without close frame");
        unknown_dev.receive(&buf[..read], now()).unwrap();
        if let Some(event) = unknown_dev.poll_event() {
            match event {
                DeviceEvent::Closed(close) => break close,
                other => panic!("expected NotPaired close, got {other:?}"),
            }
        }
    };
    assert_eq!(close.code, CloseCode::NotPaired);

    for task in tasks {
        task.abort();
    }
}
