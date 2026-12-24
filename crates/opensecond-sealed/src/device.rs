//! The device's side of a sealed session, the initiator (`docs/sealed.md`, "The state machine").
//!
//! [`Device`] does no I/O. Its driver writes what [`Device::take_output`] gives to the byte
//! stream, hands what it reads to [`Device::receive`], and takes [`DeviceEvent`]s from
//! [`Device::poll_event`]. Deadlines, pings after silence and reconnecting are the driver's.

use std::collections::VecDeque;

use opensecond_identity::{Host, MachineId, PublicKey, Role, UnixMillis, sealed_prologue};
use snow::HandshakeState;

use crate::cipher::{Cipher, OpenError};
use crate::extensions::Extensions;
use crate::frame::{HANDSHAKE_FRAME, Inbox, RECORD_FRAME, push_frame};
use crate::hello::{Hello, HelloError, StatementError};
use crate::ik::IkClientPayload;
use crate::noise::{Side, handshake, handshake_ik_initiator};
use crate::preamble::{MAGIC, MachinePreamble, VERSION_IK, device_preamble};
use crate::record::{AcceptKind, Close, CloseCode, MAX_DATA, Record, Ticket};
use crate::static_key::StaticKey;

/// The most bytes of frames a device sends after message 3 before it has read `accept`.
pub const EARLY_DATA: usize = 8192;

/// What a device needs to open a session to one machine through one relay.
#[derive(Debug, Clone)]
pub struct DeviceConfig {
    /// The device's static key, signed by its identity key.
    pub static_key: StaticKey,
    /// The machine's id, from the route's URL.
    pub machine: MachineId,
    /// The relay domain, from the route's URL, in the host normal form for `https`.
    pub relay_host: Host,
    /// The machine's identity key, once the device has paired.
    pub pinned: Option<PublicKey>,
    /// The version to offer (`preamble::offer`).
    pub version: u8,
}

/// Configuration for a `Noise_IK` (version 2) 0-RTT session to a pinned server static key.
#[derive(Debug, Clone)]
pub struct IkDeviceConfig {
    /// Base device configuration (with `version == VERSION_IK`).
    pub base: DeviceConfig,
    /// The pinned machine X25519 static public key from a prior authenticated handshake.
    pub remote_static: [u8; 32],
    /// Optional encrypted 0-RTT early-data bytes carried in flight 1 (at most [`EARLY_DATA`]).
    pub early_data: Vec<u8>,
}

/// Why a device's session failed, for its logs and Connections (never sent).
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum DeviceError {
    /// No version both sides speak, or only one below the device's floor.
    #[error("no sealed version both sides speak")]
    Version,
    /// Message 2 doesn't decrypt, or a key agreement gave zeros.
    #[error("the sealed handshake failed")]
    Handshake,
    /// The machine's identity key isn't the pinned one, or doesn't give the route's id.
    #[error("the machine's key isn't the one this device knows")]
    MachineKey,
    /// The machine's static statement doesn't pass; `clock` when its time window failed.
    #[error("the machine's static statement doesn't pass")]
    Statement {
        /// The time window failed: one of the clocks is wrong.
        clock: bool,
    },
    /// The stream ended before `accept` or `close`.
    #[error("the machine refused the sealed session, or the relay closed it")]
    Refused,
    /// The session's byte stream ended without a `close`.
    #[error("the sealed session was cut")]
    Cut,
    /// A broken rule, on either side.
    #[error("the sealed session broke its protocol")]
    Protocol,
}

/// What [`Device::receive`] found that the driver must act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceEvent {
    /// The machine doesn't speak the version offered, and speaks these. The session is over;
    /// the driver may dial once more (`preamble::after_refusal`).
    Refused {
        /// The versions the machine speaks.
        versions: Vec<u8>,
    },
    /// The machine accepted the session.
    Accepted {
        /// A paired device's session, or a pairing session.
        kind: AcceptKind,
        /// The relay ticket it carried.
        ticket: Option<Ticket>,
    },
    /// Bytes of the inner stream.
    Data(Vec<u8>),
    /// The answer to a `ping`.
    Pong([u8; 8]),
    /// The machine closed the session (in place of `accept`, or later).
    Closed(Close),
}

#[derive(Debug)]
enum State {
    /// Message 1 is out; the machine's preamble is next.
    Preamble,
    /// The machine's message 2 is next.
    Message2,
    /// Message 3 is out; `accept` or `close` is next.
    Accept,
    /// The session is open.
    Open(AcceptKind),
    /// Over: nothing more is read or sent.
    Closed,
}

/// A device's sealed session.
#[derive(Debug)]
pub struct Device {
    config: DeviceConfig,
    state: State,
    handshake: Option<Box<HandshakeState>>,
    cipher: Option<Cipher>,
    inbox: Inbox,
    output: Vec<u8>,
    events: VecDeque<DeviceEvent>,
    /// Inner-stream bytes waiting for a moment they may be sent.
    held: VecDeque<Vec<u8>>,
    early_left: usize,
    handshake_hash: Option<[u8; 32]>,
    machine_key: Option<PublicKey>,
    machine_static: Option<([u8; 32], UnixMillis)>,
    pinned_remote_static: Option<[u8; 32]>,
    is_ik: bool,
    hello: Vec<u8>,
}

/// A failure, and whether a `close` has been queued for the driver to write before it ends
/// the stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{error}")]
pub struct DeviceFailure {
    /// What failed.
    pub error: DeviceError,
    /// Whether [`Device::take_output`] ends with a `close` to write first.
    pub close_queued: bool,
}

impl From<DeviceError> for DeviceFailure {
    fn from(error: DeviceError) -> Self {
        Self {
            error,
            close_queued: false,
        }
    }
}

impl Device {
    /// Starts a session: the output holds the preamble and message 1, to be sent at once.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Handshake`] when Noise can't start (no randomness).
    pub fn new(config: DeviceConfig, now: UnixMillis) -> Result<Self, DeviceError> {
        Self::start(config, now, None)
    }

    pub(crate) fn start(
        config: DeviceConfig,
        _now: UnixMillis,
        fixed_ephemeral: Option<&[u8; 32]>,
    ) -> Result<Self, DeviceError> {
        if config.version == VERSION_IK {
            return Err(DeviceError::Handshake);
        }
        let prologue = sealed_prologue(&config.machine, &config.relay_host);
        let mut state = handshake(
            Side::Initiator,
            &prologue,
            config.static_key.secret(),
            fixed_ephemeral,
        )
        .map_err(|_| DeviceError::Handshake)?;
        let mut output = device_preamble(config.version).to_vec();
        let mut message = [0_u8; 64];
        let length = state
            .write_message(&[], &mut message)
            .map_err(|_| DeviceError::Handshake)?;
        push_frame(&message[..length], &mut output);
        let hello = config.static_key.hello(Extensions::new()).encode();
        Ok(Self {
            hello,
            config,
            state: State::Preamble,
            handshake: Some(Box::new(state)),
            cipher: None,
            inbox: Inbox::default(),
            output,
            events: VecDeque::new(),
            held: VecDeque::new(),
            early_left: EARLY_DATA,
            handshake_hash: None,
            machine_key: None,
            machine_static: None,
            pinned_remote_static: None,
            is_ik: false,
        })
    }

    /// Starts a `Noise_IK` (version 2) 0-RTT session against a pinned machine X25519 static key.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Version`] if `config.base.version != VERSION_IK`,
    /// [`DeviceError::Protocol`] if `early_data` exceeds [`EARLY_DATA`], or
    /// [`DeviceError::Handshake`] when Noise cannot initialize.
    pub fn new_ik(config: IkDeviceConfig, now: UnixMillis) -> Result<Self, DeviceError> {
        Self::start_ik(config, now, None)
    }

    /// Starts a `Noise_IK` (version 2) session with a caller-supplied ephemeral key (for
    /// deterministic replay regression tests).
    ///
    /// # Errors
    ///
    /// [`DeviceError::Version`], [`DeviceError::Protocol`], or [`DeviceError::Handshake`],
    /// as for [`Device::new_ik`].
    #[doc(hidden)]
    pub fn new_ik_with_ephemeral(
        config: IkDeviceConfig,
        now: UnixMillis,
        fixed_ephemeral: [u8; 32],
    ) -> Result<Self, DeviceError> {
        Self::start_ik(config, now, Some(&fixed_ephemeral))
    }

    pub(crate) fn start_ik(
        config: IkDeviceConfig,
        now: UnixMillis,
        fixed_ephemeral: Option<&[u8; 32]>,
    ) -> Result<Self, DeviceError> {
        if config.base.version != VERSION_IK {
            return Err(DeviceError::Version);
        }
        if config.early_data.len() > EARLY_DATA {
            return Err(DeviceError::Protocol);
        }
        let prologue = sealed_prologue(&config.base.machine, &config.base.relay_host);
        let mut state = handshake_ik_initiator(
            &prologue,
            config.base.static_key.secret(),
            &config.remote_static,
            fixed_ephemeral,
        )
        .map_err(|_| DeviceError::Handshake)?;
        let early_len = config.early_data.len();
        let hello_obj = config.base.static_key.hello(Extensions::new());
        let hello = hello_obj.encode();
        let payload = IkClientPayload {
            client_time: now,
            hello: hello_obj,
            early_data: config.early_data,
        }
        .encode()
        .map_err(|_| DeviceError::Protocol)?;
        let mut message = vec![0_u8; payload.len() + 128];
        let length = state
            .write_message(&payload, &mut message)
            .map_err(|_| DeviceError::Handshake)?;
        let mut output = device_preamble(config.base.version).to_vec();
        push_frame(&message[..length], &mut output);
        Ok(Self {
            hello,
            config: config.base,
            state: State::Preamble,
            handshake: Some(Box::new(state)),
            cipher: None,
            inbox: Inbox::default(),
            output,
            events: VecDeque::new(),
            held: VecDeque::new(),
            early_left: EARLY_DATA.saturating_sub(early_len),
            handshake_hash: None,
            machine_key: None,
            machine_static: None,
            pinned_remote_static: Some(config.remote_static),
            is_ik: true,
        })
    }

    /// The bytes to write to the stream now.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// Whether there are bytes to write.
    #[must_use]
    pub fn has_output(&self) -> bool {
        !self.output.is_empty()
    }

    /// The next event, if any.
    pub fn poll_event(&mut self) -> Option<DeviceEvent> {
        self.events.pop_front()
    }

    /// The handshake hash `h`, once message 2 has passed.
    #[must_use]
    pub const fn handshake_hash(&self) -> Option<[u8; 32]> {
        self.handshake_hash
    }

    /// The machine's identity key, once message 2 has passed.
    #[must_use]
    pub const fn machine_key(&self) -> Option<PublicKey> {
        self.machine_key
    }

    /// The machine's authenticated X25519 static key and statement expiry, once message 2 passes.
    #[must_use]
    pub const fn machine_static_key(&self) -> Option<([u8; 32], UnixMillis)> {
        self.machine_static
    }

    /// The sealed protocol version offered by this session.
    #[must_use]
    pub const fn version(&self) -> u8 {
        self.config.version
    }

    /// Whether this session uses `Noise_IK` (version 2).
    #[must_use]
    pub const fn is_ik(&self) -> bool {
        self.is_ik
    }

    /// Whether the session is open, and of which kind.
    #[must_use]
    pub const fn open_kind(&self) -> Option<AcceptKind> {
        match self.state {
            State::Open(kind) => Some(kind),
            _ => None,
        }
    }

    /// Whether the session is over.
    #[must_use]
    pub const fn is_closed(&self) -> bool {
        matches!(self.state, State::Closed)
    }

    /// Takes bytes the stream delivered.
    ///
    /// # Errors
    ///
    /// [`DeviceFailure`] when the session fails; the driver writes any queued output (a
    /// `close`), then closes its connection.
    pub fn receive(&mut self, bytes: &[u8], now: UnixMillis) -> Result<(), DeviceFailure> {
        if matches!(self.state, State::Closed) {
            return Ok(());
        }
        self.inbox.push(bytes);
        let result = self.step(now);
        if result.is_err() {
            self.state = State::Closed;
            self.inbox.clear();
            self.held.clear();
        }
        result
    }

    fn step(&mut self, now: UnixMillis) -> Result<(), DeviceFailure> {
        loop {
            match self.state {
                State::Preamble => {
                    let Some(preamble) = self.read_preamble()? else {
                        return Ok(());
                    };
                    match preamble {
                        MachinePreamble::Speaks(_) => self.state = State::Message2,
                        MachinePreamble::Refused(versions) => {
                            self.events.push_back(DeviceEvent::Refused { versions });
                            self.state = State::Closed;
                            self.inbox.clear();
                            return Ok(());
                        }
                    }
                }
                State::Message2 => {
                    let frame = self
                        .inbox
                        .frame(&HANDSHAKE_FRAME)
                        .map_err(|_| DeviceError::Protocol)?;
                    let Some(frame) = frame else {
                        return Ok(());
                    };
                    self.read_message2(&frame, now)?;
                }
                State::Accept | State::Open(_) => {
                    let frame = self
                        .inbox
                        .frame(&RECORD_FRAME)
                        .map_err(|_| DeviceError::Protocol)?;
                    let Some(frame) = frame else {
                        return Ok(());
                    };
                    self.read_record(&frame)?;
                }
                State::Closed => return Ok(()),
            }
        }
    }

    fn read_preamble(&mut self) -> Result<Option<MachinePreamble>, DeviceError> {
        let Some(head) = self.inbox.peek(5) else {
            return Ok(None);
        };
        if head[..4] != MAGIC {
            return Err(DeviceError::Protocol);
        }
        let version = head[4];
        if version == 0 {
            let Some(count) = self.inbox.peek(6).map(|bytes| usize::from(bytes[5])) else {
                return Ok(None);
            };
            let Some(all) = self.inbox.take(6 + count) else {
                return Ok(None);
            };
            return Ok(Some(MachinePreamble::Refused(all[6..].to_vec())));
        }
        if version != self.config.version {
            return Err(DeviceError::Protocol);
        }
        self.inbox.take(5);
        Ok(Some(MachinePreamble::Speaks(version)))
    }

    fn read_message2(&mut self, frame: &[u8], now: UnixMillis) -> Result<(), DeviceFailure> {
        let mut state = self.handshake.take().ok_or(DeviceError::Protocol)?;
        let mut payload = vec![0_u8; frame.len()];
        let length = state
            .read_message(frame, &mut payload)
            .map_err(|_| DeviceError::Handshake)?;
        let hello = Hello::parse(&payload[..length]).map_err(|error| match error {
            HelloError::Key => DeviceError::MachineKey,
            HelloError::Expires => DeviceError::Statement { clock: true },
            _ => DeviceError::Protocol,
        })?;
        if hello.identity.machine_id() != self.config.machine
            || self
                .config
                .pinned
                .is_some_and(|pinned| pinned != hello.identity)
        {
            return Err(DeviceError::MachineKey.into());
        }
        let remote: [u8; 32] = if self.is_ik {
            self.pinned_remote_static.ok_or(DeviceError::Handshake)?
        } else {
            state
                .get_remote_static()
                .and_then(|key| key.try_into().ok())
                .ok_or(DeviceError::Handshake)?
        };
        hello
            .check(Role::Machine, &remote, now)
            .map_err(|error| DeviceError::Statement {
                clock: matches!(error, StatementError::Window(_)),
            })?;
        if !self.is_ik {
            let mut message = vec![0_u8; self.hello.len() + 128];
            let length = state
                .write_message(&self.hello, &mut message)
                .map_err(|_| DeviceError::Handshake)?;
            push_frame(&message[..length], &mut self.output);
        }
        let hash: [u8; 32] = state
            .get_handshake_hash()
            .try_into()
            .map_err(|_| DeviceError::Handshake)?;
        let transport = state
            .into_transport_mode()
            .map_err(|_| DeviceError::Handshake)?;
        self.cipher = Some(Cipher::new(transport, now));
        self.handshake_hash = Some(hash);
        self.machine_key = Some(hello.identity);
        self.machine_static = Some((remote, hello.expires));
        self.state = State::Accept;
        self.flush_held()?;
        Ok(())
    }

    fn read_record(&mut self, frame: &[u8]) -> Result<(), DeviceFailure> {
        let cipher = self.cipher.as_mut().ok_or(DeviceError::Protocol)?;
        let record = match cipher.open(frame) {
            Ok(record) => record,
            Err(OpenError::Decrypt) => return Err(DeviceError::Protocol.into()),
            Err(OpenError::Record(_)) => return Err(self.protocol_close()),
        };
        match (&self.state, record) {
            (_, Record::Close(close)) => {
                self.events.push_back(DeviceEvent::Closed(close));
                self.state = State::Closed;
                self.inbox.clear();
                self.held.clear();
            }
            (State::Accept, Record::Accept(accept)) => {
                self.state = State::Open(accept.kind);
                self.events.push_back(DeviceEvent::Accepted {
                    kind: accept.kind,
                    ticket: accept.ticket,
                });
                if accept.kind == AcceptKind::Device {
                    self.flush_held()?;
                } else {
                    // The machine drops early data in a pairing session; a device holding
                    // tokens sends none of them there.
                    self.held.clear();
                }
            }
            (State::Open(_), Record::Data(bytes)) => {
                self.events.push_back(DeviceEvent::Data(bytes));
            }
            (_, Record::Ping(bytes)) => self.seal(&Record::Pong(bytes))?,
            (_, Record::Pong(bytes)) => self.events.push_back(DeviceEvent::Pong(bytes)),
            (_, Record::Rekey | Record::Padding | Record::Ignored(_)) => {}
            // An `accept` again, a record before `accept`, or a machine's `data` before it.
            _ => return Err(self.protocol_close()),
        }
        Ok(())
    }

    fn protocol_close(&mut self) -> DeviceFailure {
        let queued = self
            .seal(&Record::Close(Close::new(CloseCode::Protocol, "")))
            .is_ok();
        DeviceFailure {
            error: DeviceError::Protocol,
            close_queued: queued,
        }
    }

    fn seal(&mut self, record: &Record) -> Result<(), DeviceFailure> {
        let cipher = self.cipher.as_mut().ok_or(DeviceError::Protocol)?;
        cipher
            .seal(record, &mut self.output)
            .map_err(|_| DeviceError::Protocol.into())
    }

    /// Sends what the inner stream holds as far as the state allows: everything once a device
    /// session is open, up to the early-data budget after message 3, nothing before it.
    fn flush_held(&mut self) -> Result<(), DeviceFailure> {
        while let Some(chunk) = self.held.front() {
            match self.state {
                State::Open(_) => {}
                State::Accept if chunk.len() + 3 + 16 + 2 <= self.early_left => {
                    self.early_left -= chunk.len() + 3 + 16 + 2;
                }
                _ => return Ok(()),
            }
            let chunk = self.held.pop_front().unwrap_or_default();
            self.seal(&Record::Data(chunk))?;
        }
        Ok(())
    }

    /// Queues bytes of the inner stream: sent now in an open session, as early data (at most
    /// 8,192 bytes of frames) right after message 3, and otherwise once a device session opens.
    ///
    /// # Errors
    ///
    /// [`DeviceFailure`] when the session can't seal any more.
    pub fn send(&mut self, bytes: &[u8]) -> Result<(), DeviceFailure> {
        if matches!(self.state, State::Closed) {
            return Ok(());
        }
        for chunk in bytes.chunks(MAX_DATA) {
            self.held.push_back(chunk.to_vec());
        }
        self.flush_held()
    }

    /// Sends a `ping` with `bytes`.
    ///
    /// # Errors
    ///
    /// [`DeviceFailure`] when the session can't seal any more.
    pub fn ping(&mut self, bytes: [u8; 8]) -> Result<(), DeviceFailure> {
        if self.cipher.is_none() || matches!(self.state, State::Closed) {
            return Ok(());
        }
        self.seal(&Record::Ping(bytes))
    }

    /// Rekeys when an hour has passed since the last rekey and records were sent since.
    ///
    /// # Errors
    ///
    /// [`DeviceFailure`] when the session can't seal any more.
    pub fn tick(&mut self, now: UnixMillis) -> Result<(), DeviceFailure> {
        let Some(cipher) = self.cipher.as_mut() else {
            return Ok(());
        };
        if matches!(self.state, State::Closed) {
            return Ok(());
        }
        cipher
            .tick(now, &mut self.output)
            .map_err(|_| DeviceError::Protocol.into())
    }

    /// Closes the session with `code`: the driver writes the output, then closes its
    /// connection.
    pub fn close(&mut self, code: CloseCode, reason: &str) {
        if self.cipher.is_some() && !matches!(self.state, State::Closed) {
            self.seal(&Record::Close(Close::new(code, reason)))
                .unwrap_or(());
        }
        self.state = State::Closed;
        self.held.clear();
    }

    /// The byte stream ended.
    ///
    /// # Errors
    ///
    /// [`DeviceError::Refused`] before `accept` or `close`, [`DeviceError::Cut`] in an open
    /// session without a `close`, [`DeviceError::Protocol`] inside a frame.
    pub fn end_of_stream(&mut self) -> Result<(), DeviceError> {
        let state = std::mem::replace(&mut self.state, State::Closed);
        match state {
            State::Closed => Ok(()),
            _ if !self.inbox.is_empty() => Err(DeviceError::Protocol),
            State::Open(_) => Err(DeviceError::Cut),
            State::Preamble | State::Message2 | State::Accept => Err(DeviceError::Refused),
        }
    }

    /// Seals a plaintext as it is (the vectors' records that break the rules).
    #[cfg(test)]
    pub(crate) fn seal_raw(&mut self, plaintext: &[u8]) {
        if let Some(cipher) = self.cipher.as_mut() {
            cipher.seal_plaintext(plaintext, &mut self.output).unwrap();
        }
    }
}
