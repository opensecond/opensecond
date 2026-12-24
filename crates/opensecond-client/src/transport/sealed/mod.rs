//! Sealed sessions (`docs/sealed.md`, ADR 0008): [`Sealed`], a [`Transport`] that carries
//! each request on an inner stream of one Noise session with the machine, through a route
//! that can't read or change it, and [`RelayDial`], the relay route it runs on.
//!
//! A [`Sealed`] is one session. It dials and handshakes on its own I/O thread as soon as it
//! is opened, and requests may be sent at once: the first go out as early data, right after
//! message 3. A session lives until the machine, the route or this device closes it; how it
//! ended, and what to do next ([`Reconnect`]), is data the caller acts on
//! ([`Sealed::outcome`]): nothing here sleeps or dials again on its own, except once after a
//! version refusal, as `docs/sealed.md` says. After 23 hours, or when the relay asks for a
//! handover, [`Sealed::wants_successor`] says it is time to open the next session and move
//! new requests to it.
//!
//! Every failure is a [`TransportError`] with a [`SealedError`] in its source chain
//! ([`SealedError::find`]). A request is [`NotSent`](TransportErrorKind::NotSent) whenever the
//! machine can't have run it: the session failed or was refused before `accept`, or the
//! stream never carried a byte of it.

mod dial;
mod duct;
mod error;
mod http;
mod io;
mod pairing;
mod relay;
mod tickets;
mod tunnel;

#[cfg(test)]
mod tests;

use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;
use std::time::{Duration, Instant};

use opensecond_identity::{PublicKey, UnixMillis};
use opensecond_sealed::preamble::{SPEAKS, offer_for_mode};
pub use opensecond_sealed::{AcceptKind, CloseCode, StaticKey};

pub use dial::{Dial, RouteBinding, RouteNotice};
pub use error::{Reconnect, RelayClose, SealedError};
pub use pairing::{PairError, PairingDevice};
pub use relay::{RelayDial, RelayStream, RelayUrlError};
pub use tickets::{MemoryTickets, TicketStore};
pub use tunnel::Tunnel;

use super::{Answer, Request, Timeouts, Transport, TransportError, TransportErrorKind};
use io::{Command, IoWake, Phase, Shared, WAKE};

/// A session's timers (`docs/sealed.md`, "Timers"). The defaults are the protocol's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timers {
    /// The longest a dial takes: the connection, TLS and the WebSocket's upgrade. 10 s.
    pub dial: Duration,
    /// From the stream's opening to message 2. 10 s.
    pub message2: Duration,
    /// From message 3 to `accept` or `close`. 5 s.
    pub accept: Duration,
    /// While an inner stream is open, the silence after which the device sends a `ping`.
    /// 30 s.
    pub ping_after: Duration,
    /// The wait for any record after that `ping`, past which the connection is dead. 15 s.
    pub dead_after: Duration,
    /// From `accept` to the moment the next session should take new requests. 23 hours.
    pub successor: Duration,
}

impl Default for Timers {
    fn default() -> Self {
        Self {
            dial: Duration::from_secs(10),
            message2: Duration::from_secs(10),
            accept: Duration::from_secs(5),
            ping_after: Duration::from_secs(30),
            dead_after: Duration::from_secs(15),
            successor: Duration::from_hours(23),
        }
    }
}

/// What a session is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// A paired device's session: the device holds tokens for the machine. Kind `pairing` in
    /// answer means the machine has forgotten it ([`SealedError::Forgotten`]).
    Device,
    /// A pairing session, for a device without tokens, opened once a code is typed
    /// ([`Sealed::pair`]).
    Pairing,
}

/// How to open a session: the device's static key, the machine's pinned key, the versions to
/// offer, and the timers.
#[derive(Debug, Clone)]
pub struct SealedConfig {
    static_key: StaticKey,
    pinned: Option<PublicKey>,
    pinned_static: Option<[u8; 32]>,
    purpose: Purpose,
    listed: Option<Vec<u8>>,
    floor: Option<u8>,
    timers: Timers,
    /// The versions this device speaks (the build's, but for tests of refusals).
    speaks: Vec<u8>,
}

impl SealedConfig {
    /// A paired device's session, with its static key (made from its identity key, at most a
    /// day old: `StaticKey::generate` and `StaticKey::is_due`).
    #[must_use]
    pub fn device(static_key: StaticKey) -> Self {
        Self::new(static_key, Purpose::Device)
    }

    /// A pairing session, for a device that holds no tokens for the machine.
    #[must_use]
    pub fn pairing(static_key: StaticKey) -> Self {
        Self::new(static_key, Purpose::Pairing)
    }

    fn new(static_key: StaticKey, purpose: Purpose) -> Self {
        Self {
            static_key,
            pinned: None,
            pinned_static: None,
            purpose,
            listed: None,
            floor: None,
            timers: Timers::default(),
            speaks: SPEAKS.to_vec(),
        }
    }

    /// The machine's identity key, pinned when the device paired: message 2 must carry it.
    #[must_use]
    pub fn with_pinned(mut self, key: PublicKey) -> Self {
        self.pinned = Some(key);
        self
    }

    /// The machine's pinned X25519 static key from a prior verified session, enabling `Noise_IK`
    /// (version 2) negotiation for device sessions.
    #[must_use]
    pub fn with_pinned_static(mut self, key: [u8; 32]) -> Self {
        self.pinned_static = Some(key);
        self
    }

    pub(crate) fn allow_ik(&self) -> bool {
        self.purpose == Purpose::Device && self.pinned_static.is_some()
    }

    pub(crate) fn pinned_static(&self) -> Option<[u8; 32]> {
        self.pinned_static
    }

    /// The versions the machine's route list names (`sealed`); without one, the highest this
    /// device speaks is offered.
    #[must_use]
    pub fn with_listed(mut self, versions: &[u8]) -> Self {
        self.listed = Some(versions.to_vec());
        self
    }

    /// The highest version the machine has proved it speaks, below which this device never
    /// goes ([`Sealed::version`] gives the one a session completed at).
    #[must_use]
    pub fn with_floor(mut self, floor: u8) -> Self {
        self.floor = Some(floor);
        self
    }

    /// Other timers (tests run them short).
    #[must_use]
    pub fn with_timers(mut self, timers: Timers) -> Self {
        self.timers = timers;
        self
    }

    #[cfg(test)]
    fn with_speaks(mut self, speaks: &[u8]) -> Self {
        self.speaks = speaks.to_vec();
        self
    }
}

/// How a session ended, and what the device does next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionOutcome {
    /// Why it ended: [`SealedError::Closed`] when this device closed it.
    pub reason: SealedError,
    /// What to do next, with any random wait already drawn.
    pub reconnect: Reconnect,
}

/// Where a session is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    /// Dialling, or in the handshake.
    Opening,
    /// `accept` came: a paired device's session, or a pairing session.
    Open(AcceptKind),
    /// Over.
    Closed(SessionOutcome),
}

/// One sealed session to a machine over the route `D` dials, and a [`Transport`] that sends
/// each request on an inner stream of it.
///
/// The I/O thread owns the stream; callers stay on their own threads, write their requests
/// and read their answers through bounded buffers, so a slow side pushes back on the other.
/// An answer's body (an event stream, a file) can last as long as the session.
pub struct Sealed<D: Dial> {
    dial: Arc<D>,
    shared: Arc<Shared>,
    binding: RouteBinding,
    timers: Timers,
    tickets: Arc<dyn TicketStore>,
}

impl<D: Dial + 'static> Sealed<D> {
    /// Opens a session: its I/O thread dials at once, shows the ticket `tickets` holds for the
    /// route, and handshakes; tickets the machine gives are saved there.
    ///
    /// # Errors
    ///
    /// [`SealedError::Version`] when no version may be offered (none this device speaks is
    /// listed, or all are below the floor); the system's error when the thread or its poll
    /// can't be made. Both are [`NotSent`](TransportErrorKind::NotSent).
    pub fn open(
        dial: D,
        config: SealedConfig,
        tickets: Arc<dyn TicketStore>,
    ) -> Result<Self, TransportError> {
        let version = offer_for_mode(
            &config.speaks,
            config.listed.as_deref(),
            config.floor,
            config.allow_ik(),
        )
        .map_err(|_| SealedError::Version.into_transport(TransportErrorKind::NotSent))?;
        let system = |error: std::io::Error| {
            TransportError::new(error).with_kind(TransportErrorKind::NotSent)
        };
        let poll = mio::Poll::new().map_err(system)?;
        let waker = mio::Waker::new(poll.registry(), WAKE).map_err(system)?;
        let shared = Arc::new(Shared::new(Arc::new(IoWake::new(waker))));
        let dial = Arc::new(dial);
        let binding = dial.route();
        let timers = config.timers;
        let thread = {
            let dial = Arc::clone(&dial);
            let shared = Arc::clone(&shared);
            let tickets = Arc::clone(&tickets);
            move || io::run(&*dial, &config, &*tickets, &shared, poll, version)
        };
        std::thread::Builder::new()
            .name(format!("sealed {}", binding.machine))
            .spawn(thread)
            .map_err(system)?;
        Ok(Self {
            dial,
            shared,
            binding,
            timers,
            tickets,
        })
    }
}

impl<D: Dial> Sealed<D> {
    /// Waits until the session is open (`accept` came) or over, at most `timeout`.
    ///
    /// # Errors
    ///
    /// The session failed or was refused ([`NotSent`](TransportErrorKind::NotSent), with its
    /// [`SealedError`]), or it didn't open in time (a timeout, also `NotSent`).
    pub fn wait_open(&self, timeout: Duration) -> Result<AcceptKind, TransportError> {
        match self.shared.wait_open(Some(Instant::now() + timeout)) {
            Phase::Open(kind) => Ok(kind),
            Phase::Closed(outcome) => {
                Err(outcome.reason.into_transport(TransportErrorKind::NotSent))
            }
            Phase::Opening => Err(SealedError::Timeout.into_transport(TransportErrorKind::NotSent)),
        }
    }

    /// Where the session is now.
    #[must_use]
    pub fn state(&self) -> SessionState {
        match self.shared.lock().phase.clone() {
            Phase::Opening => SessionState::Opening,
            Phase::Open(kind) => SessionState::Open(kind),
            Phase::Closed(outcome) => SessionState::Closed(outcome),
        }
    }

    /// How the session ended, once it has.
    #[must_use]
    pub fn outcome(&self) -> Option<SessionOutcome> {
        match self.state() {
            SessionState::Closed(outcome) => Some(outcome),
            _ => None,
        }
    }

    /// The machine's identity key, once message 2 has passed: the key to pin after pairing.
    #[must_use]
    pub fn machine_key(&self) -> Option<PublicKey> {
        self.shared.lock().machine_key
    }

    /// The machine's authenticated X25519 static key and expiry, once message 2 has passed.
    #[must_use]
    pub fn machine_static_key(&self) -> Option<([u8; 32], UnixMillis)> {
        self.shared.lock().machine_static_key
    }

    /// The version the session completed at, once open: the machine has proved it speaks it,
    /// so it may raise this device's floor for the machine.
    #[must_use]
    pub fn version(&self) -> Option<u8> {
        self.shared.lock().version
    }

    /// Whether it is time to open the next session and move new requests to it: 23 hours
    /// after `accept`, or at the moment drawn within the relay's `drain` window.
    #[must_use]
    pub fn wants_successor(&self) -> bool {
        let view = self.shared.lock();
        let now = Instant::now();
        let aged = view
            .opened_at
            .is_some_and(|opened| now >= opened + self.timers.successor);
        let drained = view.drain_at.is_some_and(|at| now >= at);
        aged || drained
    }

    /// The moment the relay's `drain` asks for the next session, if it sent one.
    #[must_use]
    pub fn drain_at(&self) -> Option<Instant> {
        self.shared.lock().drain_at
    }

    /// The route the session runs on.
    #[must_use]
    pub fn route(&self) -> &RouteBinding {
        &self.binding
    }

    /// The dialler.
    #[must_use]
    pub fn dial(&self) -> &D {
        &self.dial
    }

    /// Closes the session now, with `normal`: open streams fail.
    pub fn close(&self) {
        self.shared.command(Command::Close);
    }

    /// Takes no new requests, and closes the session once the open ones have finished (a
    /// session whose successor took over).
    pub fn close_when_idle(&self) {
        self.shared.command(Command::CloseWhenIdle);
    }

    fn shared(&self) -> &Shared {
        &self.shared
    }

    fn tickets(&self) -> &dyn TicketStore {
        &*self.tickets
    }
}

impl<D: Dial> Transport for Sealed<D> {
    fn send(&self, request: Request<'_>, timeouts: Timeouts) -> Result<Answer, TransportError> {
        http::exchange(&self.shared, &self.binding, request, timeouts)
    }

    fn base_url(&self) -> Cow<'_, str> {
        Cow::Owned(self.binding.url())
    }
}

/// The session closes once its open streams have finished; their answers can still be read.
impl<D: Dial> Drop for Sealed<D> {
    fn drop(&mut self) {
        self.close_when_idle();
    }
}

impl<D: Dial> fmt::Debug for Sealed<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Sealed")
            .field("route", &self.binding.url())
            .field("dial", &self.dial)
            .field("state", &self.state())
            .finish_non_exhaustive()
    }
}
