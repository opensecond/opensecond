//! A sealed session's I/O thread (ADR 0008, section 4): it owns the stream, registered with a
//! `mio::Poll`, runs the [`Device`] state machine over it, and polls the inner yamux over an
//! in-memory pipe, with a [`Waker`] that wakes the same poll. Callers reach it through
//! [`Shared`]'s commands and each inner stream's [`Duct`].

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::pin::Pin;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll as TaskPoll, Wake, Waker};
use std::time::{Duration, Instant, SystemTime};

use futures::io::{AsyncRead, AsyncWrite};
use mio::{Events, Interest, Poll, Token};
use opensecond_api::relay;
use opensecond_identity::{PublicKey, UnixMillis};
use opensecond_sealed::preamble::{VERSION_IK, VERSION_XX, after_refusal};
use opensecond_sealed::{
    AcceptKind, CloseCode, Device, DeviceConfig, DeviceError, DeviceEvent, IkDeviceConfig,
    MAX_DATA, Ticket,
};

use super::super::TransportErrorKind;
use super::dial::{Dial, RouteBinding, RouteNotice};
use super::duct::Duct;
use super::error::SealedError;
use super::tickets::TicketStore;
use super::{Purpose, SealedConfig, SessionOutcome};

/// The stream's token.
const STREAM: Token = Token(0);
/// The waker's token.
pub(super) const WAKE: Token = Token(1);
/// The most inner streams open at once.
const MAX_STREAMS: usize = 64;
/// An inner stream's window, fixed.
const WINDOW: usize = 256 * 1024;
/// Bytes waiting for the stream past which yamux's writes wait.
const OUT_LIMIT: usize = 256 * 1024;
/// How long a session's last bytes and the stream's end get once it is over.
const LINGER: Duration = Duration::from_secs(1);
/// The longest wait without a look at the timers (rekeying is due within an hour).
const IDLE_WAKE: Duration = Duration::from_secs(60);

/// Wakes the I/O thread: from a caller, or from yamux's futures.
#[derive(Debug)]
pub(super) struct IoWake {
    waker: mio::Waker,
    woken: AtomicBool,
}

impl IoWake {
    pub(super) fn new(waker: mio::Waker) -> Self {
        Self {
            waker,
            woken: AtomicBool::new(false),
        }
    }

    /// Asks the I/O thread for another look.
    pub(super) fn wake_io(&self) {
        self.woken.store(true, Ordering::Release);
        self.waker.wake().unwrap_or(());
    }

    fn take(&self) -> bool {
        self.woken.swap(false, Ordering::AcqRel)
    }
}

impl Wake for IoWake {
    fn wake(self: Arc<Self>) {
        self.wake_io();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.wake_io();
    }
}

/// What a caller asks of the I/O thread.
#[derive(Debug)]
pub(super) enum Command {
    /// Open an inner stream for this duct.
    Open(Arc<Duct>),
    /// Close the session now, with `normal`.
    Close,
    /// Take no new streams, and close once the open ones have finished.
    CloseWhenIdle,
    /// A pairing session paired: it is the new row's device session.
    Paired,
}

/// Where a session is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Phase {
    Opening,
    Open(AcceptKind),
    Closed(SessionOutcome),
}

/// The session as callers see it.
#[derive(Debug)]
pub(super) struct SessionView {
    pub(super) phase: Phase,
    pub(super) commands: VecDeque<Command>,
    pub(super) handshake_hash: Option<[u8; 32]>,
    pub(super) machine_key: Option<PublicKey>,
    pub(super) machine_static_key: Option<([u8; 32], UnixMillis)>,
    pub(super) version: Option<u8>,
    pub(super) opened_at: Option<Instant>,
    pub(super) drain_at: Option<Instant>,
}

/// What the I/O thread and callers share.
#[derive(Debug)]
pub(super) struct Shared {
    view: Mutex<SessionView>,
    changed: Condvar,
    pub(super) wake: Arc<IoWake>,
}

impl Shared {
    pub(super) fn new(wake: Arc<IoWake>) -> Self {
        Self {
            view: Mutex::new(SessionView {
                phase: Phase::Opening,
                commands: VecDeque::new(),
                handshake_hash: None,
                machine_key: None,
                machine_static_key: None,
                version: None,
                opened_at: None,
                drain_at: None,
            }),
            changed: Condvar::new(),
            wake,
        }
    }

    pub(super) fn lock(&self) -> MutexGuard<'_, SessionView> {
        self.view.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Queues `command` and wakes the I/O thread.
    pub(super) fn command(&self, command: Command) {
        self.lock().commands.push_back(command);
        self.wake.wake_io();
    }

    /// Waits until the session has left `Opening`, or until `deadline`.
    pub(super) fn wait_open(&self, deadline: Option<Instant>) -> Phase {
        let mut view = self.lock();
        loop {
            if view.phase != Phase::Opening {
                return view.phase.clone();
            }
            match deadline {
                None => {
                    view = self
                        .changed
                        .wait(view)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                Some(deadline) => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Phase::Opening;
                    }
                    view = self
                        .changed
                        .wait_timeout(view, left)
                        .unwrap_or_else(PoisonError::into_inner)
                        .0;
                }
            }
        }
    }

    fn update(&self, change: impl FnOnce(&mut SessionView)) {
        change(&mut self.lock());
        self.changed.notify_all();
    }
}

/// The I/O thread: dials, runs the session (and once more after a version refusal), then
/// fails what is left and records how the session ended.
pub(super) fn run<D: Dial>(
    dial: &D,
    config: &SealedConfig,
    tickets: &dyn TicketStore,
    shared: &Shared,
    mut poll: Poll,
    mut version: u8,
) {
    let binding = dial.route();
    let mut waiting = VecDeque::new();
    let mut retried = false;
    let reason = loop {
        let place = Place {
            dial,
            config,
            tickets,
            shared,
            binding: &binding,
        };
        match place.session(&mut poll, version, &mut waiting) {
            End::Refused(versions) if !retried => {
                match after_refusal(&config.speaks, &versions, config.floor) {
                    Ok(next) => {
                        version = next;
                        retried = true;
                    }
                    Err(_) => break SealedError::Version,
                }
            }
            End::Over(SealedError::Refused | SealedError::Handshake | SealedError::Relay(_))
                if version == VERSION_IK
                    && !retried
                    && config.floor.is_none_or(|floor| VERSION_XX >= floor) =>
            {
                // The server may have rotated its X25519 static key since pinning (causing a
                // handshake cut / relay 4499 reset): fall back once to Noise_XX transparently.
                version = VERSION_XX;
                retried = true;
            }
            End::Refused(_) => break SealedError::Version,
            End::Over(reason) => break reason,
        }
    };
    for duct in waiting {
        duct.fail(reason.clone(), TransportErrorKind::NotSent);
    }
    let reconnect = reason.reconnect();
    shared.update(|view| {
        for command in view.commands.drain(..) {
            if let Command::Open(duct) = command {
                duct.fail(reason.clone(), TransportErrorKind::NotSent);
            }
        }
        view.phase = Phase::Closed(SessionOutcome { reason, reconnect });
    });
}

/// How one dialled session ended.
enum End {
    /// The machine doesn't speak the version offered, and speaks these.
    Refused(Vec<u8>),
    /// Over, for this reason.
    Over(SealedError),
}

/// What a session runs with.
struct Place<'a, D: Dial> {
    dial: &'a D,
    config: &'a SealedConfig,
    tickets: &'a dyn TicketStore,
    shared: &'a Shared,
    binding: &'a RouteBinding,
}

impl<D: Dial> Place<'_, D> {
    fn session(&self, poll: &mut Poll, version: u8, waiting: &mut VecDeque<Arc<Duct>>) -> End {
        let deadline = Instant::now() + self.config.timers.dial;
        let mut stream = match self.dial.dial(deadline) {
            Ok(stream) => stream,
            Err(error) => {
                if let Some(sealed) = SealedError::find(&error) {
                    return End::Over(sealed.clone());
                }
                if error.is_timeout() {
                    return End::Over(SealedError::Timeout);
                }
                return End::Over(SealedError::Unreachable(error.to_string()));
            }
        };
        let now = unix_now();
        if let Some(ticket) = self
            .tickets
            .load(&self.binding.machine, &self.binding.host)
            .filter(|ticket| ticket.expires > now)
            && self.dial.show_ticket(&mut stream, &ticket).is_err()
        {
            return End::Over(SealedError::Refused);
        }
        if poll
            .registry()
            .register(&mut stream, STREAM, Interest::READABLE | Interest::WRITABLE)
            .is_err()
        {
            return End::Over(SealedError::Refused);
        }
        let base = DeviceConfig {
            static_key: self.config.static_key.clone(),
            machine: self.binding.machine,
            relay_host: self.binding.host.clone(),
            pinned: self.config.pinned,
            version,
        };
        let device = if version == VERSION_IK
            && let Some(remote_static) = self.config.pinned_static()
        {
            Device::new_ik(
                IkDeviceConfig {
                    base,
                    remote_static,
                    early_data: Vec::new(),
                },
                now,
            )
        } else {
            Device::new(base, now)
        };
        let device = match device {
            Ok(device) => device,
            Err(error) => {
                poll.registry().deregister(&mut stream).unwrap_or(());
                return End::Over(device_error(error));
            }
        };
        let pipe = Rc::new(RefCell::new(PipeState::default()));
        let mut yamux_config = yamux::Config::default();
        yamux_config
            .set_max_num_streams(MAX_STREAMS)
            .set_max_connection_receive_window(Some(MAX_STREAMS * WINDOW))
            .set_split_send_size(MAX_DATA);
        let started = Instant::now();
        let mut session = Session {
            place: self,
            version,
            stream,
            device,
            out: Vec::new(),
            out_at: 0,
            pipe: Rc::clone(&pipe),
            yamux: yamux::Connection::new(Pipe(pipe), yamux_config, yamux::Mode::Client),
            opening: VecDeque::new(),
            active: Vec::new(),
            kind: None,
            started,
            message3_at: None,
            last_record: started,
            watch_from: None,
            ping_sent: None,
            close_when_idle: false,
        };
        let end = session.run(poll, waiting);
        let reason = match &end {
            End::Refused(_) => None,
            End::Over(reason) => Some(reason.clone()),
        };
        session.finish(poll, reason.as_ref(), waiting);
        end
    }
}

/// One dialled session.
struct Session<'a, 'p, D: Dial> {
    place: &'p Place<'a, D>,
    version: u8,
    stream: D::Stream,
    device: Device,
    /// Bytes for the stream, from `out_at`.
    out: Vec<u8>,
    out_at: usize,
    pipe: Rc<RefCell<PipeState>>,
    yamux: yamux::Connection<Pipe>,
    /// Ducts to open as inner streams.
    opening: VecDeque<Arc<Duct>>,
    active: Vec<Inner>,
    /// The kind `accept` gave, once it came.
    kind: Option<AcceptKind>,
    /// When the stream opened.
    started: Instant,
    /// When message 3 went out.
    message3_at: Option<Instant>,
    /// When the last bytes arrived.
    last_record: Instant,
    /// When inner streams were last seen open after none were.
    watch_from: Option<Instant>,
    /// When the `ping` now unanswered went out.
    ping_sent: Option<Instant>,
    close_when_idle: bool,
}

impl<D: Dial> Session<'_, '_, D> {
    fn timers(&self) -> &super::Timers {
        &self.place.config.timers
    }

    fn run(&mut self, poll: &mut Poll, waiting: &mut VecDeque<Arc<Duct>>) -> End {
        let waker = Waker::from(Arc::clone(&self.place.shared.wake));
        let mut events = Events::with_capacity(16);
        loop {
            let over = match self.read() {
                Err(End::Refused(versions)) => return End::Refused(versions),
                Err(End::Over(reason)) => Some(reason),
                Ok(()) => None,
            };
            if over.is_none()
                && let Some(reason) = self.commands(waiting)
            {
                return End::Over(reason);
            }
            self.admit(waiting);
            if let Err(reason) = self.drive(&waker) {
                return End::Over(over.unwrap_or(reason));
            }
            if let Some(reason) = over {
                // A session that is over still hands the bytes it read to its streams.
                for _ in 0..8 {
                    if !self.place.shared.wake.take() || self.drive(&waker).is_err() {
                        break;
                    }
                }
                return End::Over(reason);
            }
            if let Some(reason) = self.check_timers() {
                return End::Over(reason);
            }
            if let Err(reason) = self.write() {
                return End::Over(reason);
            }
            if self.close_when_idle
                && self.active.is_empty()
                && self.opening.is_empty()
                && waiting.is_empty()
            {
                self.device.close(CloseCode::Normal, "");
                return End::Over(SealedError::Closed);
            }
            if self.place.shared.wake.take() {
                continue;
            }
            let timeout = self.next_wake();
            match poll.poll(&mut events, Some(timeout)) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return End::Over(self.broken()),
            }
        }
    }

    /// The failure of the stream itself: before `accept`, the machine refused; after, the
    /// session was cut.
    fn broken(&self) -> SealedError {
        if self.kind.is_some() {
            SealedError::Cut
        } else {
            SealedError::Refused
        }
    }

    /// Reads the stream until `WouldBlock`, and acts on what the device makes of it.
    fn read(&mut self) -> Result<(), End> {
        let mut buffer = vec![0_u8; 16 * 1024];
        loop {
            match self.stream.read(&mut buffer) {
                Ok(0) => return Err(End::Over(self.end_of_stream())),
                Ok(length) => {
                    self.last_record = Instant::now();
                    if let Err(failure) = self.device.receive(&buffer[..length], unix_now()) {
                        return Err(End::Over(device_error(failure.error)));
                    }
                    self.after_receive()?;
                }
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => break,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Err(End::Over(self.broken())),
            }
        }
        while let Some(notice) = self.place.dial.take_notice(&mut self.stream) {
            if let RouteNotice::Drain { within } = notice {
                let at = Instant::now() + random_up_to(within);
                self.place.shared.update(|view| view.drain_at = Some(at));
            }
        }
        Ok(())
    }

    /// The stream ended: why, from the relay's close and the device's state.
    fn end_of_stream(&mut self) -> SealedError {
        let mut relay_close = None;
        while let Some(notice) = self.place.dial.take_notice(&mut self.stream) {
            if let RouteNotice::Closed(close) = notice {
                relay_close = Some(close);
            }
        }
        let device = self.device.end_of_stream();
        match relay_close {
            Some(close) if close.code != 1000 && close.code != 1005 => SealedError::Relay(close),
            _ => match device {
                Ok(()) => SealedError::Cut,
                Err(error) => device_error(error),
            },
        }
    }

    /// Takes the device's events after bytes arrived.
    fn after_receive(&mut self) -> Result<(), End> {
        if self.message3_at.is_none()
            && let Some(hash) = self.device.handshake_hash()
        {
            self.message3_at = Some(Instant::now());
            let key = self.device.machine_key();
            self.place.shared.update(|view| {
                view.handshake_hash = Some(hash);
                view.machine_key = key;
                view.machine_static_key = self.device.machine_static_key();
            });
        }
        while let Some(event) = self.device.poll_event() {
            match event {
                DeviceEvent::Refused { versions } => return Err(End::Refused(versions)),
                DeviceEvent::Accepted { kind, ticket } => self.accepted(kind, ticket)?,
                DeviceEvent::Data(bytes) => {
                    let mut pipe = self.pipe.borrow_mut();
                    pipe.inbound.extend(bytes);
                    if let Some(reader) = pipe.reader.take() {
                        reader.wake();
                    }
                }
                DeviceEvent::Pong(_) => {}
                DeviceEvent::Closed(close) => {
                    return Err(End::Over(SealedError::Machine(close.code)));
                }
            }
        }
        Ok(())
    }

    fn accepted(&mut self, kind: AcceptKind, ticket: Option<Ticket>) -> Result<(), End> {
        if let Some(ticket) = ticket {
            self.place.tickets.save(
                &self.place.binding.machine,
                &self.place.binding.host,
                relay::Ticket {
                    id: ticket.id,
                    expires: ticket.expires,
                    signature: ticket.signature,
                },
            );
        }
        match (self.place.config.purpose, kind) {
            // Forgotten there: no token goes into this session.
            (Purpose::Device, AcceptKind::Pairing) => {
                self.device.close(CloseCode::Normal, "");
                return Err(End::Over(SealedError::Forgotten));
            }
            (Purpose::Pairing, AcceptKind::Device) => {
                self.device.close(CloseCode::Normal, "");
                return Err(End::Over(SealedError::AlreadyPaired));
            }
            _ => {}
        }
        self.kind = Some(kind);
        let now = Instant::now();
        let version = self.version;
        self.place.shared.update(|view| {
            view.phase = Phase::Open(kind);
            view.opened_at = Some(now);
            view.version = Some(version);
        });
        Ok(())
    }

    /// Takes the callers' commands.
    fn commands(&mut self, waiting: &mut VecDeque<Arc<Duct>>) -> Option<SealedError> {
        let commands: Vec<Command> = self.place.shared.lock().commands.drain(..).collect();
        for command in commands {
            match command {
                Command::Open(duct) if self.close_when_idle => {
                    duct.fail(SealedError::Closed, TransportErrorKind::NotSent);
                }
                Command::Open(duct) => waiting.push_back(duct),
                Command::Close => {
                    self.device.close(CloseCode::Normal, "");
                    return Some(SealedError::Closed);
                }
                Command::CloseWhenIdle => self.close_when_idle = true,
                Command::Paired => {
                    self.kind = Some(AcceptKind::Device);
                    self.place
                        .shared
                        .update(|view| view.phase = Phase::Open(AcceptKind::Device));
                }
            }
        }
        None
    }

    /// Moves waiting ducts to the streams to open, once streams may open: after message 2
    /// in a device session (their first bytes go as early data), after `accept` in a pairing
    /// session, where early data would be dropped.
    fn admit(&mut self, waiting: &mut VecDeque<Arc<Duct>>) {
        waiting.retain(|duct| !duct.is_abandoned());
        let ready = match self.place.config.purpose {
            Purpose::Device => self.device.handshake_hash().is_some(),
            Purpose::Pairing => self.kind.is_some(),
        };
        if !ready {
            return;
        }
        while self.active.len() + self.opening.len() < MAX_STREAMS {
            let Some(duct) = waiting.pop_front() else {
                break;
            };
            self.opening.push_back(duct);
        }
    }

    /// Polls yamux and the inner streams until nothing moves, and seals what yamux wrote.
    fn drive(&mut self, waker: &Waker) -> Result<(), SealedError> {
        let mut context = Context::from_waker(waker);
        for _ in 0..64 {
            let mut progress = false;
            self.pipe.borrow_mut().blocked = self.out.len() - self.out_at > OUT_LIMIT;
            while let Some(duct) = self.opening.front() {
                if duct.is_abandoned() {
                    self.opening.pop_front();
                    progress = true;
                    continue;
                }
                match self.yamux.poll_new_outbound(&mut context) {
                    TaskPoll::Ready(Ok(stream)) => {
                        if let Some(duct) = self.opening.pop_front() {
                            self.active.push(Inner::new(stream, duct));
                        }
                        progress = true;
                    }
                    TaskPoll::Ready(Err(_)) => return Err(SealedError::Protocol),
                    TaskPoll::Pending => break,
                }
            }
            let accepted = self.kind == Some(AcceptKind::Device);
            for inner in &mut self.active {
                progress |= inner.step(&mut context, accepted);
            }
            let before = self.active.len();
            self.active.retain(|inner| !inner.finished);
            progress |= self.active.len() != before;
            let unread = self.pipe.borrow().inbound.len();
            loop {
                match self.yamux.poll_next_inbound(&mut context) {
                    // The device is the only side that opens streams.
                    TaskPoll::Ready(Some(Ok(stream))) => {
                        drop(stream);
                        progress = true;
                    }
                    TaskPoll::Ready(Some(Err(_))) => {
                        self.device.close(CloseCode::Protocol, "");
                        return Err(SealedError::Protocol);
                    }
                    TaskPoll::Ready(None) => return Err(self.broken()),
                    TaskPoll::Pending => break,
                }
            }
            progress |= self.pipe.borrow().inbound.len() != unread;
            let outbound = std::mem::take(&mut self.pipe.borrow_mut().outbound);
            if !outbound.is_empty() {
                self.device
                    .send(&outbound)
                    .map_err(|failure| device_error(failure.error))?;
                progress = true;
            }
            if !progress {
                break;
            }
        }
        Ok(())
    }

    /// Writes what is queued for the stream, as far as it takes it.
    fn write(&mut self) -> Result<(), SealedError> {
        let output = self.device.take_output();
        if !output.is_empty() {
            if self.out_at == self.out.len() {
                self.out.clear();
                self.out_at = 0;
            }
            self.out.extend_from_slice(&output);
        }
        while self.out_at < self.out.len() {
            match self.stream.write(&self.out[self.out_at..]) {
                Ok(0) => return Err(self.broken()),
                Ok(length) => self.out_at += length,
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return Ok(()),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(_) => return Err(self.broken()),
            }
        }
        self.out.clear();
        self.out_at = 0;
        if self.pipe.borrow().blocked
            && let Some(writer) = self.pipe.borrow_mut().writer.take()
        {
            writer.wake();
        }
        match self.stream.flush() {
            Ok(()) => Ok(()),
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                Ok(())
            }
            Err(_) => Err(self.broken()),
        }
    }

    /// The handshake's deadlines; once open, the rekey, and the `ping` after silence while an
    /// inner stream is open.
    fn check_timers(&mut self) -> Option<SealedError> {
        let now = Instant::now();
        if self.kind.is_none() {
            let late = match self.message3_at {
                None => now >= self.started + self.timers().message2,
                Some(at) => now >= at + self.timers().accept,
            };
            return late.then_some(SealedError::Timeout);
        }
        if let Err(failure) = self.device.tick(unix_now()) {
            return Some(device_error(failure.error));
        }
        if self.active.is_empty() {
            self.watch_from = None;
            self.ping_sent = None;
            return None;
        }
        let quiet_since = self.quiet_since(now);
        if let Some(sent) = self.ping_sent {
            if self.last_record > sent {
                self.ping_sent = None;
            } else if now >= sent + self.timers().dead_after {
                return Some(SealedError::Timeout);
            }
        }
        if self.ping_sent.is_none() && now >= quiet_since + self.timers().ping_after {
            let mut bytes = [0_u8; 8];
            getrandom::getrandom(&mut bytes).unwrap_or(());
            if let Err(failure) = self.device.ping(bytes) {
                return Some(device_error(failure.error));
            }
            self.ping_sent = Some(now);
        }
        None
    }

    /// Since when the session has been quiet while a stream was open.
    fn quiet_since(&mut self, now: Instant) -> Instant {
        let watch = *self.watch_from.get_or_insert(now);
        watch.max(self.last_record)
    }

    /// How long the poll may wait: until the next timer.
    fn next_wake(&mut self) -> Duration {
        let now = Instant::now();
        let at = if self.kind.is_none() {
            match self.message3_at {
                None => self.started + self.timers().message2,
                Some(at) => at + self.timers().accept,
            }
        } else if self.active.is_empty() {
            now + IDLE_WAKE
        } else if let Some(sent) = self.ping_sent {
            sent + self.timers().dead_after
        } else {
            self.quiet_since(now) + self.timers().ping_after
        };
        at.saturating_duration_since(now).min(IDLE_WAKE)
    }

    /// Writes the session's last bytes (a `close`, when one is queued), ends the device's side
    /// of the stream, and fails the inner streams still open.
    fn finish(
        &mut self,
        poll: &mut Poll,
        reason: Option<&SealedError>,
        waiting: &mut VecDeque<Arc<Duct>>,
    ) {
        let until = Instant::now() + LINGER;
        let mut events = Events::with_capacity(4);
        let mut finished = false;
        while Instant::now() < until {
            if self.write().is_err() {
                break;
            }
            if self.out_at < self.out.len() {
                let left = until.saturating_duration_since(Instant::now());
                poll.poll(&mut events, Some(left.min(Duration::from_millis(50))))
                    .unwrap_or(());
                continue;
            }
            let done = if finished {
                self.stream.flush()
            } else {
                finished = true;
                self.place.dial.finish(&mut self.stream)
            };
            match done {
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    let left = until.saturating_duration_since(Instant::now());
                    poll.poll(&mut events, Some(left.min(Duration::from_millis(50))))
                        .unwrap_or(());
                }
                _ => break,
            }
        }
        poll.registry().deregister(&mut self.stream).unwrap_or(());
        // Streams not opened yet wait for the next dial, or fail with the session.
        for duct in self.opening.drain(..).rev() {
            waiting.push_front(duct);
        }
        let Some(reason) = reason else {
            return;
        };
        let accepted = self.kind == Some(AcceptKind::Device);
        for inner in self.active.drain(..) {
            let kind = if accepted && inner.duct.written() {
                TransportErrorKind::Sent
            } else {
                TransportErrorKind::NotSent
            };
            inner.duct.fail(reason.clone(), kind);
        }
    }
}

/// One open inner stream.
struct Inner {
    stream: yamux::Stream,
    duct: Arc<Duct>,
    /// Request bytes taken from the duct, from `out_at`.
    out: Vec<u8>,
    out_at: usize,
    finished: bool,
}

impl Inner {
    fn new(stream: yamux::Stream, duct: Arc<Duct>) -> Self {
        Self {
            stream,
            duct,
            out: Vec::new(),
            out_at: 0,
            finished: false,
        }
    }

    /// Moves the request into the stream and the answer into the duct; whether anything
    /// moved. A stream whose answer ended, or whose caller is done, is finished (dropping it
    /// ends or resets it).
    fn step(&mut self, context: &mut Context<'_>, accepted: bool) -> bool {
        if self.duct.is_abandoned() {
            self.finished = true;
            return true;
        }
        let mut progress = false;
        loop {
            if self.out_at == self.out.len() {
                self.out = self.duct.take_outgoing(MAX_DATA);
                self.out_at = 0;
                if self.out.is_empty() {
                    break;
                }
            }
            match Pin::new(&mut self.stream).poll_write(context, &self.out[self.out_at..]) {
                TaskPoll::Ready(Ok(length)) if length > 0 => {
                    self.out_at += length;
                    self.duct.mark_written();
                    progress = true;
                }
                TaskPoll::Ready(_) => return self.failed(accepted),
                TaskPoll::Pending => break,
            }
        }
        let mut buffer = [0_u8; 16 * 1024];
        loop {
            let room = self.duct.room().min(buffer.len());
            if room == 0 {
                break;
            }
            match Pin::new(&mut self.stream).poll_read(context, &mut buffer[..room]) {
                TaskPoll::Ready(Ok(0)) => {
                    self.duct.end();
                    self.finished = true;
                    return true;
                }
                TaskPoll::Ready(Ok(length)) => {
                    self.duct.push_incoming(&buffer[..length]);
                    progress = true;
                }
                TaskPoll::Ready(Err(_)) => return self.failed(accepted),
                TaskPoll::Pending => break,
            }
        }
        progress
    }

    /// The stream was reset or broke.
    fn failed(&mut self, accepted: bool) -> bool {
        let kind = if accepted && self.duct.written() {
            TransportErrorKind::Sent
        } else {
            TransportErrorKind::NotSent
        };
        self.duct.fail(SealedError::Cut, kind);
        self.finished = true;
        true
    }
}

/// The in-memory byte pipe yamux runs over: decrypted `data` in, bytes to seal out.
#[derive(Debug, Default)]
pub(super) struct PipeState {
    pub(super) inbound: VecDeque<u8>,
    pub(super) outbound: Vec<u8>,
    /// No more bytes come in.
    pub(super) ended: bool,
    /// The stream is behind: yamux's writes wait.
    pub(super) blocked: bool,
    pub(super) reader: Option<Waker>,
    pub(super) writer: Option<Waker>,
}

/// yamux's side of the pipe.
#[derive(Debug)]
pub(super) struct Pipe(pub(super) Rc<RefCell<PipeState>>);

impl AsyncRead for Pipe {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut [u8],
    ) -> TaskPoll<io::Result<usize>> {
        let mut pipe = self.0.borrow_mut();
        if !pipe.inbound.is_empty() {
            let length = buffer.len().min(pipe.inbound.len());
            for (slot, byte) in buffer.iter_mut().zip(pipe.inbound.drain(..length)) {
                *slot = byte;
            }
            return TaskPoll::Ready(Ok(length));
        }
        if pipe.ended {
            return TaskPoll::Ready(Ok(0));
        }
        pipe.reader = Some(context.waker().clone());
        TaskPoll::Pending
    }
}

impl AsyncWrite for Pipe {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> TaskPoll<io::Result<usize>> {
        let mut pipe = self.0.borrow_mut();
        if pipe.blocked {
            pipe.writer = Some(context.waker().clone());
            return TaskPoll::Pending;
        }
        pipe.outbound.extend_from_slice(buffer);
        TaskPoll::Ready(Ok(buffer.len()))
    }

    fn poll_flush(self: Pin<&mut Self>, _: &mut Context<'_>) -> TaskPoll<io::Result<()>> {
        TaskPoll::Ready(Ok(()))
    }

    fn poll_close(self: Pin<&mut Self>, _: &mut Context<'_>) -> TaskPoll<io::Result<()>> {
        TaskPoll::Ready(Ok(()))
    }
}

/// The device's error as the session's.
pub(super) fn device_error(error: DeviceError) -> SealedError {
    match error {
        DeviceError::Version => SealedError::Version,
        DeviceError::Handshake => SealedError::Handshake,
        DeviceError::MachineKey => SealedError::MachineKey,
        DeviceError::Statement { clock } => SealedError::Statement { clock },
        DeviceError::Refused => SealedError::Refused,
        DeviceError::Cut => SealedError::Cut,
        _ => SealedError::Protocol,
    }
}

/// The wall clock, for the statements' time windows.
pub(super) fn unix_now() -> UnixMillis {
    UnixMillis::try_from(SystemTime::now()).unwrap_or(UnixMillis::MAX)
}

/// A random moment within `window`.
fn random_up_to(window: Duration) -> Duration {
    let mut bytes = [0_u8; 8];
    if getrandom::getrandom(&mut bytes).is_err() {
        return Duration::ZERO;
    }
    let millis = u64::try_from(window.as_millis()).unwrap_or(u64::MAX);
    Duration::from_millis(u64::from_le_bytes(bytes) % millis.saturating_add(1))
}
