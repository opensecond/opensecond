//! A device connection (relay.md, "Device connections"): the relay copies its bytes onto one
//! yamux stream on the machine's uplink and back, without reading them, and limits what it can
//! see: connections, the machine's marks, tickets, bytes and time.

use std::pin::pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use bytes::Bytes;
use futures_util::io::{AsyncReadExt as _, AsyncWriteExt as _};
use futures_util::stream::{SplitSink, SplitStream};
use futures_util::{SinkExt as _, StreamExt as _};
use opensecond_identity::MachineId;
use tokio::sync::{Mutex, OwnedSemaphorePermit, oneshot};
use tokio::time::Instant;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode as WsCloseCode;
use tokio_tungstenite::tungstenite::{self, Message};

use super::io::{LastFrame, SharedStream};
use super::limit::ClientAddr;
use super::metrics::Kind;
use super::upgrade::Socket;
use opensecond_api::relay::{DeviceControl, Drain};

use super::wire::{DeviceClose, MarkKind, Ticket, TicketId};
use super::{Command, Gateway, MAX_WRITE, Machine, Slot, id_prefix, now_millis};

/// Bytes each way before the mark.
const UNMARKED_BYTES: usize = 16 * 1024;
/// How long the relay waits for the device's answer to its close.
const CLOSE_LINGER: Duration = Duration::from_secs(2);
/// How often the connection's deadlines are looked at.
const TICK: Duration = Duration::from_millis(250);

/// The device's first message: its ticket, or the first of its bytes.
enum First {
    Ticket(Ticket),
    Bytes(Bytes),
    /// Closed, or failed, before it said anything.
    Gone,
    Refuse(DeviceClose),
}

async fn first_message(socket: &mut Socket, deadline: Duration) -> First {
    let read = async {
        loop {
            return match socket.next().await {
                Some(Ok(Message::Text(text))) => {
                    match serde_json::from_str::<DeviceControl>(text.as_str()) {
                        Ok(DeviceControl::Ticket(ticket)) => First::Ticket(ticket),
                        // A type this version doesn't know: a connection without a ticket.
                        Ok(DeviceControl::Unknown) => First::Bytes(Bytes::new()),
                        Ok(DeviceControl::Drain(_)) | Err(_) => {
                            First::Refuse(DeviceClose::BadRequest)
                        }
                    }
                }
                Some(Ok(Message::Binary(bytes))) => First::Bytes(bytes),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => continue,
                Some(Err(tungstenite::Error::Capacity(_))) => First::Refuse(DeviceClose::TooLarge),
                Some(Ok(Message::Close(_)) | Err(_)) | None => First::Gone,
            };
        }
    };
    tokio::time::timeout(deadline, read)
        .await
        .unwrap_or(First::Refuse(DeviceClose::Timeout))
}

/// Closes `socket` with `close`, and waits briefly for the device's answer.
async fn close_socket(mut socket: Socket, close: DeviceClose) {
    drop(socket.send(close_message(close)).await);
    linger(&mut socket).await;
}

fn close_message(close: DeviceClose) -> Message {
    Message::Close(Some(CloseFrame {
        code: WsCloseCode::from(close.code()),
        reason: close.reason().into(),
    }))
}

async fn linger<S: futures_util::Stream + Unpin>(source: &mut S) {
    drop(
        tokio::time::timeout(CLOSE_LINGER, async {
            while source.next().await.is_some() {}
        })
        .await,
    );
}

/// Runs a device connection to `id` from `client`, until it ends.
pub(super) async fn run(
    gateway: Arc<Gateway>,
    mut socket: Socket,
    id: MachineId,
    client: ClientAddr,
) {
    let timings = gateway.config.timings;
    let metrics = Arc::clone(&gateway.metrics);
    let first = first_message(&mut socket, timings.handshake).await;
    let (ticket, early) = match first {
        First::Ticket(ticket) => (Some(ticket), None),
        First::Bytes(bytes) => (None, Some(bytes)),
        First::Gone => {
            gateway.failed_handshake(client);
            metrics.device_refused("dropped");
            return;
        }
        First::Refuse(close) => {
            if close == DeviceClose::Timeout {
                gateway.failed_handshake(client);
            }
            metrics.device_refused(close.label());
            return close_socket(socket, close).await;
        }
    };
    if *gateway.moving.borrow() {
        metrics.device_refused(DeviceClose::Moving.label());
        return close_socket(socket, DeviceClose::Moving).await;
    }
    let Some(machine) = gateway.machine(&id).await else {
        metrics.device_refused(DeviceClose::Offline.label());
        return close_socket(socket, DeviceClose::Offline).await;
    };
    let now = now_millis();
    let ticket = ticket.filter(|ticket| {
        ticket.expires > now
            && !machine.budget.is_retired(ticket.id, now)
            && ticket
                .verify(&machine.key, gateway.config.relay_domain.clone())
                .is_ok()
    });
    let shown = ticket.as_ref().map(|ticket| (ticket.id, ticket.expires));
    let slot = match machine.budget.admit(client, shown.map(|(id, _)| id)) {
        Ok(slot) => slot,
        Err(refused) => {
            metrics.limit_hit(refused.limit);
            let close = DeviceClose::Limit(refused.retry);
            metrics.device_refused(close.label());
            return close_socket(socket, close).await;
        }
    };
    let (reply, opened) = oneshot::channel();
    let opened = if machine.commands.send(Command::Open(reply)).await.is_ok() {
        opened.await.ok().flatten()
    } else {
        None
    };
    let Some(opened) = opened else {
        metrics.device_refused(DeviceClose::Offline.label());
        return close_socket(socket, DeviceClose::Offline).await;
    };
    metrics.device_opened();
    let pipe = Pipe {
        gateway: &gateway,
        machine: &machine,
        stream: opened.stream,
        mark: opened.mark.clone(),
        unmarked: AtomicBool::new(true),
        up: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
        device_frame: LastFrame::new(),
        session_byte: LastFrame::new(),
    };
    pipe.device_frame.touch();
    pipe.session_byte.touch();
    let started = Instant::now();
    let (end, kind) = pipe
        .run(socket, opened.mark, slot, early, client, shown)
        .await;
    metrics.device_closed(kind, end.label());
    tracing::debug!(
        machine = %id_prefix(&id),
        kind = ?kind,
        code = end.label(),
        up = pipe.up.load(Ordering::Relaxed),
        down = pipe.down.load(Ordering::Relaxed),
        seconds = started.elapsed().as_secs(),
        "device connection ended"
    );
}

/// How a device connection ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    /// The relay closed it with this code.
    Close(DeviceClose),
    /// The device closed it.
    DeviceClosed,
    /// The socket died without a close.
    Dropped,
}

impl End {
    fn label(self) -> &'static str {
        match self {
            Self::Close(close) => close.label(),
            Self::DeviceClosed => "1000",
            Self::Dropped => "dropped",
        }
    }
}

/// One device connection's copy, and what it counts.
struct Pipe<'a> {
    gateway: &'a Arc<Gateway>,
    machine: &'a Machine,
    stream: SharedStream,
    /// The machine's mark as it stands: set before the bytes the machine sent after it.
    mark: tokio::sync::watch::Receiver<Option<MarkKind>>,
    unmarked: AtomicBool,
    up: AtomicUsize,
    down: AtomicUsize,
    device_frame: LastFrame,
    session_byte: LastFrame,
}

type Sink = Mutex<SplitSink<Socket, Message>>;

/// Room in the machine's and the box's copy buffers for one message.
struct Room {
    _machine: OwnedSemaphorePermit,
    _box: OwnedSemaphorePermit,
    metrics: Arc<super::Metrics>,
    bytes: i64,
}

impl Drop for Room {
    fn drop(&mut self) {
        self.metrics.buffered(-self.bytes);
    }
}

impl Pipe<'_> {
    /// Counts `n` bytes one way; false when an unmarked connection goes over its 16 KiB.
    fn count(&self, counter: &AtomicUsize, n: usize) -> bool {
        let total = counter.fetch_add(n, Ordering::Relaxed) + n;
        total <= UNMARKED_BYTES
            || !self.unmarked.load(Ordering::Relaxed)
            || self.mark.borrow().is_some()
    }

    /// Room for `n` bytes: the machine's connections wait for the machine's share, and a
    /// connection that can't have the box's within `full` is closed.
    async fn room(&self, n: usize) -> Result<Room, DeviceClose> {
        let permits = u32::try_from(n).unwrap_or(u32::MAX);
        let metrics = &self.gateway.metrics;
        let machine =
            if let Ok(permit) = Arc::clone(&self.machine.buffer).try_acquire_many_owned(permits) {
                permit
            } else {
                metrics.window_stall();
                Arc::clone(&self.machine.buffer)
                    .acquire_many_owned(permits)
                    .await
                    .map_err(|_| DeviceClose::Offline)?
            };
        let boxed = if let Ok(permit) =
            Arc::clone(&self.gateway.box_buffer).try_acquire_many_owned(permits)
        {
            permit
        } else {
            metrics.window_stall();
            let wait = Arc::clone(&self.gateway.box_buffer).acquire_many_owned(permits);
            tokio::time::timeout(self.gateway.config.timings.full, wait)
                .await
                .map_err(|_| DeviceClose::Full)?
                .map_err(|_| DeviceClose::Full)?
        };
        let bytes = i64::try_from(n).unwrap_or(i64::MAX);
        metrics.buffered(bytes);
        Ok(Room {
            _machine: machine,
            _box: boxed,
            metrics: Arc::clone(metrics),
            bytes,
        })
    }

    /// Device to machine: the device's binary messages onto the stream.
    async fn up(&self, source: &mut SplitStream<Socket>, early: Option<Bytes>) -> End {
        let mut writer = self.stream.clone();
        let mut next = early.map(|bytes| Ok(Message::Binary(bytes)));
        loop {
            let message = match next.take() {
                Some(message) => Some(message),
                None => source.next().await,
            };
            match message {
                Some(Ok(Message::Binary(bytes))) => {
                    self.device_frame.touch();
                    if bytes.is_empty() {
                        continue;
                    }
                    if !self.count(&self.up, bytes.len()) {
                        return End::Close(DeviceClose::Unmarked);
                    }
                    let room = match self.room(bytes.len()).await {
                        Ok(room) => room,
                        Err(close) => return End::Close(close),
                    };
                    if writer.write_all(&bytes).await.is_err() {
                        return End::Close(DeviceClose::Offline);
                    }
                    drop(room);
                    self.gateway.metrics.to_machine(bytes.len());
                    self.machine
                        .bytes
                        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    self.session_byte.touch();
                }
                Some(Ok(Message::Text(_))) => return End::Close(DeviceClose::BadRequest),
                Some(Ok(Message::Ping(_) | Message::Pong(_) | Message::Frame(_))) => {
                    self.device_frame.touch();
                }
                Some(Ok(Message::Close(_))) | None => {
                    // The device closed: the relay ends the stream.
                    drop(writer.close().await);
                    return End::DeviceClosed;
                }
                Some(Err(tungstenite::Error::Capacity(_))) => {
                    return End::Close(DeviceClose::TooLarge);
                }
                Some(Err(_)) => return End::Dropped,
            }
        }
    }

    /// Machine to device: the stream's bytes into binary messages of at most 16 KiB.
    async fn down(&self, sink: &Sink) -> End {
        let mut reader = self.stream.clone();
        let mut buffer = vec![0; MAX_WRITE];
        loop {
            let n = match reader.read(&mut buffer).await {
                Ok(0) => {
                    return End::Close(if self.stream.was_reset() {
                        DeviceClose::Reset
                    } else {
                        DeviceClose::Ended
                    });
                }
                Ok(n) => n,
                Err(_) => return End::Close(DeviceClose::Offline),
            };
            if !self.count(&self.down, n) {
                return End::Close(DeviceClose::Unmarked);
            }
            let room = match self.room(n).await {
                Ok(room) => room,
                Err(close) => return End::Close(close),
            };
            let message = Message::Binary(Bytes::copy_from_slice(&buffer[..n]));
            if sink.lock().await.send(message).await.is_err() {
                return End::Dropped;
            }
            drop(room);
            self.gateway.metrics.to_device(n);
            self.machine.bytes.fetch_add(n as u64, Ordering::Relaxed);
            self.session_byte.touch();
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "one loop over everything that can end a device connection, one arm each"
    )]
    /// Copies both ways until the connection ends: how, and the kind it had then.
    async fn run(
        &self,
        socket: Socket,
        mut mark: tokio::sync::watch::Receiver<Option<MarkKind>>,
        mut slot: Slot,
        early: Option<Bytes>,
        client: ClientAddr,
        shown: Option<(TicketId, opensecond_identity::UnixMillis)>,
    ) -> (End, Kind) {
        let timings = self.gateway.config.timings;
        let metrics = &self.gateway.metrics;
        let (sink, mut source) = socket.split();
        let sink: Sink = Mutex::new(sink);
        let opened = Instant::now();
        let mut kind = Kind::Unmarked;
        let mut pairing_until: Option<Instant> = None;
        let mut drain = self.gateway.drain.subscribe();
        let mut moving = self.gateway.moving.subscribe();
        let mut marks_open = true;
        let mut drains_open = true;
        let mut moves_open = true;
        let end = {
            let mut up = pin!(self.up(&mut source, early));
            let mut down = pin!(self.down(&sink));
            let mut tick = tokio::time::interval(TICK);
            let mut ping = tokio::time::interval(timings.ping);
            ping.tick().await;
            loop {
                tokio::select! {
                    end = &mut up => break end,
                    end = &mut down => break end,
                    changed = mark.changed(), if marks_open => {
                        if changed.is_err() {
                            marks_open = false;
                            continue;
                        }
                        let Some(marked) = *mark.borrow_and_update() else { continue };
                        if kind == Kind::Device {
                            continue;
                        }
                        let to = match marked {
                            MarkKind::Device => {
                                slot.mark_device();
                                Kind::Device
                            }
                            MarkKind::Pairing => {
                                if let Err(refused) = slot.mark_pairing() {
                                    metrics.limit_hit(refused.limit);
                                    break End::Close(DeviceClose::Limit(refused.retry));
                                }
                                pairing_until.get_or_insert(Instant::now() + timings.pairing);
                                Kind::Pairing
                            }
                            MarkKind::Declined => Kind::Declined,
                        };
                        if kind == Kind::Unmarked {
                            metrics.mark_time(opened.elapsed());
                        }
                        if to != kind {
                            metrics.device_marked(kind, to);
                            kind = to;
                        }
                        if to == Kind::Device {
                            pairing_until = None;
                        }
                        self.unmarked.store(false, Ordering::Relaxed);
                    }
                    changed = drain.changed(), if drains_open => {
                        if changed.is_err() {
                            drains_open = false;
                            continue;
                        }
                        let within = *drain.borrow_and_update();
                        if let Some(within) = within
                            && let Ok(text) = serde_json::to_string(&DeviceControl::Drain(Drain { within }))
                        {
                            let send = async { sink.lock().await.send(Message::text(text)).await };
                            drop(tokio::time::timeout(Duration::from_secs(1), send).await);
                        }
                    }
                    changed = moving.changed(), if moves_open => {
                        if changed.is_err() {
                            moves_open = false;
                            continue;
                        }
                        if *moving.borrow_and_update() {
                            break End::Close(DeviceClose::Moving);
                        }
                    }
                    _ = ping.tick() => {
                        // A connection busy writing to a slow device skips its ping: the
                        // silence below still catches a device that is gone.
                        if let Ok(mut sink) = sink.try_lock() {
                            drop(tokio::time::timeout(Duration::from_secs(1), sink.send(Message::Ping(Bytes::new()))).await);
                        }
                    }
                    _ = tick.tick() => {
                        if kind == Kind::Unmarked && opened.elapsed() >= timings.mark {
                            break End::Close(DeviceClose::Timeout);
                        }
                        if pairing_until.is_some_and(|until| Instant::now() >= until) {
                            break End::Close(DeviceClose::Timeout);
                        }
                        if self.device_frame.since() >= timings.silence {
                            break End::Dropped;
                        }
                        if self.session_byte.since() >= timings.idle {
                            break End::Close(DeviceClose::Idle);
                        }
                    }
                }
            }
        };
        // A connection that ended unmarked counts against its address, and retires the
        // ticket it showed, before anything else can use it (never a `declined` one).
        let unmarked_end = kind == Kind::Unmarked
            || matches!(
                end,
                End::Close(DeviceClose::Timeout | DeviceClose::Unmarked)
            );
        if unmarked_end && kind != Kind::Declined {
            self.gateway.failed_handshake(client);
            if let Some((ticket, expires)) = shown {
                self.machine.budget.retire([ticket], expires);
            }
        }
        drop(slot);
        let mut sink = sink.into_inner();
        match end {
            End::Close(close) => {
                drop(sink.send(close_message(close)).await);
                linger(&mut source).await;
            }
            End::DeviceClosed => {
                drop(sink.close().await);
            }
            End::Dropped => {}
        }
        (end, kind)
    }
}

async fn close_wt(send: &mut quinn::SendStream, close: DeviceClose) {
    use crate::quic::{WT_FRAME_CONTROL, encode_wt_frame};
    let payload = serde_json::json!({
        "type": "close",
        "code": close.code(),
        "reason": close.reason(),
    })
    .to_string();
    if let Ok(frame) = encode_wt_frame(WT_FRAME_CONTROL, payload.as_bytes()) {
        drop(send.write_all(&frame).await);
    }
    drop(send.finish());
}

/// Runs one WebTransport bidirectional stream for `id` with framed control/data/ping/pong
/// messages, sharing the same admission, ticket verification, unmarked byte limit, buffer
/// budgets, marks, drains, and metrics as WebSocket device connections.
#[expect(
    clippy::too_many_lines,
    reason = "mirrors the WebSocket device pipe loop with one arm per lifecycle signal"
)]
pub(super) async fn run_webtransport(
    gateway: Arc<Gateway>,
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    id: MachineId,
    client: ClientAddr,
) {
    use crate::quic::{
        WT_FRAME_CONTROL, WT_FRAME_DATA, WT_FRAME_PING, WT_FRAME_PONG, encode_wt_frame,
        read_wt_frame,
    };

    let timings = gateway.config.timings;
    let metrics = Arc::clone(&gateway.metrics);

    let first = tokio::time::timeout(timings.handshake, read_wt_frame(&mut recv))
        .await
        .unwrap_or(Ok(None));
    let (ticket, early) = match first {
        Ok(Some((WT_FRAME_CONTROL, text))) => {
            match serde_json::from_slice::<DeviceControl>(&text) {
                Ok(DeviceControl::Ticket(ticket)) => (Some(ticket), None),
                Ok(DeviceControl::Unknown) => (None, Some(Bytes::new())),
                Ok(DeviceControl::Drain(_)) | Err(_) => {
                    metrics.device_refused(DeviceClose::BadRequest.label());
                    close_wt(&mut send, DeviceClose::BadRequest).await;
                    return;
                }
            }
        }
        Ok(Some((WT_FRAME_DATA, data))) => (None, Some(Bytes::from(data))),
        Ok(Some((WT_FRAME_PING, ping))) => {
            if let Ok(pong) = encode_wt_frame(WT_FRAME_PONG, &ping) {
                drop(send.write_all(&pong).await);
            }
            (None, None)
        }
        Ok(Some(_)) => {
            metrics.device_refused(DeviceClose::BadRequest.label());
            close_wt(&mut send, DeviceClose::BadRequest).await;
            return;
        }
        Ok(None) | Err(_) => {
            gateway.failed_handshake(client);
            metrics.device_refused("dropped");
            drop(send.finish());
            return;
        }
    };

    if *gateway.moving.borrow() {
        metrics.device_refused(DeviceClose::Moving.label());
        close_wt(&mut send, DeviceClose::Moving).await;
        return;
    }
    let Some(machine) = gateway.machine(&id).await else {
        metrics.device_refused(DeviceClose::Offline.label());
        close_wt(&mut send, DeviceClose::Offline).await;
        return;
    };
    let now = now_millis();
    let ticket = ticket.filter(|ticket| {
        ticket.expires > now
            && !machine.budget.is_retired(ticket.id, now)
            && ticket
                .verify(&machine.key, gateway.config.relay_domain.clone())
                .is_ok()
    });
    let shown = ticket.as_ref().map(|ticket| (ticket.id, ticket.expires));
    let mut slot = match machine.budget.admit(client, shown.map(|(id, _)| id)) {
        Ok(slot) => slot,
        Err(refused) => {
            metrics.limit_hit(refused.limit);
            let close = DeviceClose::Limit(refused.retry);
            metrics.device_refused(close.label());
            close_wt(&mut send, close).await;
            return;
        }
    };
    let (reply, opened) = oneshot::channel();
    let opened = if machine.commands.send(Command::Open(reply)).await.is_ok() {
        opened.await.ok().flatten()
    } else {
        None
    };
    let Some(opened) = opened else {
        metrics.device_refused(DeviceClose::Offline.label());
        close_wt(&mut send, DeviceClose::Offline).await;
        return;
    };
    metrics.device_opened();
    let pipe = Pipe {
        gateway: &gateway,
        machine: &machine,
        stream: opened.stream,
        mark: opened.mark.clone(),
        unmarked: AtomicBool::new(true),
        up: AtomicUsize::new(0),
        down: AtomicUsize::new(0),
        device_frame: LastFrame::new(),
        session_byte: LastFrame::new(),
    };
    pipe.device_frame.touch();
    pipe.session_byte.touch();
    let send = Arc::new(Mutex::new(send));
    let opened_at = Instant::now();
    let mut mark = opened.mark;
    let mut kind = Kind::Unmarked;
    let mut pairing_until: Option<Instant> = None;
    let mut drain = gateway.drain.subscribe();
    let mut moving = gateway.moving.subscribe();
    let mut marks_open = true;
    let mut drains_open = true;
    let mut moves_open = true;

    let up_fut = async {
        let mut writer = pipe.stream.clone();
        let mut pending_early = early;
        loop {
            let frame = if let Some(bytes) = pending_early.take() {
                Ok(Some((WT_FRAME_DATA, bytes.to_vec())))
            } else {
                read_wt_frame(&mut recv).await
            };
            match frame {
                Ok(Some((WT_FRAME_DATA, bytes))) => {
                    pipe.device_frame.touch();
                    if bytes.is_empty() {
                        continue;
                    }
                    if !pipe.count(&pipe.up, bytes.len()) {
                        return End::Close(DeviceClose::Unmarked);
                    }
                    let room = match pipe.room(bytes.len()).await {
                        Ok(room) => room,
                        Err(close) => return End::Close(close),
                    };
                    if writer.write_all(&bytes).await.is_err() {
                        return End::Close(DeviceClose::Offline);
                    }
                    drop(room);
                    gateway.metrics.to_machine(bytes.len());
                    machine
                        .bytes
                        .fetch_add(bytes.len() as u64, Ordering::Relaxed);
                    pipe.session_byte.touch();
                }
                Ok(Some((WT_FRAME_PING, payload))) => {
                    pipe.device_frame.touch();
                    if let Ok(pong) = encode_wt_frame(WT_FRAME_PONG, &payload) {
                        drop(send.lock().await.write_all(&pong).await);
                    }
                }
                Ok(Some((WT_FRAME_PONG, _))) => {
                    pipe.device_frame.touch();
                }
                Ok(Some(_)) => {
                    return End::Close(DeviceClose::BadRequest);
                }
                Ok(None) => {
                    drop(writer.close().await);
                    return End::DeviceClosed;
                }
                Err(_) => return End::Dropped,
            }
        }
    };

    let down_fut = async {
        let mut reader = pipe.stream.clone();
        let mut buffer = vec![0; MAX_WRITE];
        loop {
            let n = match reader.read(&mut buffer).await {
                Ok(0) => {
                    return End::Close(if pipe.stream.was_reset() {
                        DeviceClose::Reset
                    } else {
                        DeviceClose::Ended
                    });
                }
                Ok(n) => n,
                Err(_) => return End::Close(DeviceClose::Offline),
            };
            if !pipe.count(&pipe.down, n) {
                return End::Close(DeviceClose::Unmarked);
            }
            let room = match pipe.room(n).await {
                Ok(room) => room,
                Err(close) => return End::Close(close),
            };
            let Ok(frame) = encode_wt_frame(WT_FRAME_DATA, &buffer[..n]) else {
                return End::Close(DeviceClose::TooLarge);
            };
            if send.lock().await.write_all(&frame).await.is_err() {
                return End::Dropped;
            }
            drop(room);
            gateway.metrics.to_device(n);
            machine.bytes.fetch_add(n as u64, Ordering::Relaxed);
            pipe.session_byte.touch();
        }
    };

    let end = {
        let mut up_fut = pin!(up_fut);
        let mut down_fut = pin!(down_fut);
        let mut tick = tokio::time::interval(TICK);
        let mut ping = tokio::time::interval(timings.ping);
        ping.tick().await;
        loop {
            tokio::select! {
                end = &mut up_fut => break end,
                end = &mut down_fut => break end,
                changed = mark.changed(), if marks_open => {
                    if changed.is_err() {
                        marks_open = false;
                        continue;
                    }
                    let Some(marked) = *mark.borrow_and_update() else { continue };
                    if kind == Kind::Device {
                        continue;
                    }
                    let to = match marked {
                        MarkKind::Device => {
                            slot.mark_device();
                            Kind::Device
                        }
                        MarkKind::Pairing => {
                            if let Err(refused) = slot.mark_pairing() {
                                metrics.limit_hit(refused.limit);
                                break End::Close(DeviceClose::Limit(refused.retry));
                            }
                            pairing_until.get_or_insert(Instant::now() + timings.pairing);
                            Kind::Pairing
                        }
                        MarkKind::Declined => Kind::Declined,
                    };
                    if kind == Kind::Unmarked {
                        metrics.mark_time(opened_at.elapsed());
                    }
                    if to != kind {
                        metrics.device_marked(kind, to);
                        kind = to;
                    }
                    if to == Kind::Device {
                        pairing_until = None;
                    }
                    pipe.unmarked.store(false, Ordering::Relaxed);
                }
                changed = drain.changed(), if drains_open => {
                    if changed.is_err() {
                        drains_open = false;
                        continue;
                    }
                    let within = *drain.borrow_and_update();
                    if let Some(within) = within
                        && let Ok(text) = serde_json::to_string(&DeviceControl::Drain(Drain { within }))
                        && let Ok(frame) = encode_wt_frame(WT_FRAME_CONTROL, text.as_bytes())
                        && let Ok(mut guard) = send.try_lock()
                    {
                        drop(
                            tokio::time::timeout(Duration::from_secs(1), guard.write_all(&frame))
                                .await,
                        );
                    }
                }
                changed = moving.changed(), if moves_open => {
                    if changed.is_err() {
                        moves_open = false;
                        continue;
                    }
                    if *moving.borrow_and_update() {
                        break End::Close(DeviceClose::Moving);
                    }
                }
                _ = ping.tick() => {
                    if let Ok(frame) = encode_wt_frame(WT_FRAME_PING, &[])
                        && let Ok(mut guard) = send.try_lock()
                    {
                        drop(
                            tokio::time::timeout(Duration::from_secs(1), guard.write_all(&frame))
                                .await,
                        );
                    }
                }
                _ = tick.tick() => {
                    if kind == Kind::Unmarked && opened_at.elapsed() >= timings.mark {
                        break End::Close(DeviceClose::Timeout);
                    }
                    if pairing_until.is_some_and(|until| Instant::now() >= until) {
                        break End::Close(DeviceClose::Timeout);
                    }
                    if pipe.device_frame.since() >= timings.silence {
                        break End::Dropped;
                    }
                    if pipe.session_byte.since() >= timings.idle {
                        break End::Close(DeviceClose::Idle);
                    }
                }
            }
        }
    };

    let unmarked_end = kind == Kind::Unmarked
        || matches!(
            end,
            End::Close(DeviceClose::Timeout | DeviceClose::Unmarked)
        );
    if unmarked_end && kind != Kind::Declined {
        gateway.failed_handshake(client);
        if let Some((ticket, expires)) = shown {
            machine.budget.retire([ticket], expires);
        }
    }
    drop(slot);
    if let End::Close(close) = end {
        let mut guard = send.lock().await;
        close_wt(&mut guard, close).await;
    } else if end == End::DeviceClosed {
        drop(send.lock().await.finish());
    }
    metrics.device_closed(kind, end.label());
    tracing::debug!(
        machine = %id_prefix(&id),
        kind = ?kind,
        code = end.label(),
        up = pipe.up.load(Ordering::Relaxed),
        down = pipe.down.load(Ordering::Relaxed),
        seconds = opened_at.elapsed().as_secs(),
        "webtransport device stream ended"
    );
}
