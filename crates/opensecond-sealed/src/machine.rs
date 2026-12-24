//! The machine's side of a sealed session, the responder (`docs/sealed.md`, "The state
//! machine").
//!
//! [`Machine`] does no I/O. When message 3 passes it reports [`MachineEvent::Hello`] with the
//! device's identity key, and the driver decides with [`Machine::decide`] (the device's row,
//! a pairing session, or a refusal), marking the stream on the uplink before it writes the
//! output. Records that arrive before the decision are held, at most 8,192 bytes of frames, and
//! handed over only when a device session opens.

use std::collections::VecDeque;

use opensecond_identity::{Host, MachineId, PublicKey, Role, UnixMillis, sealed_prologue};
use snow::HandshakeState;

use crate::cipher::{Cipher, OpenError};
use crate::device::EARLY_DATA;
use crate::extensions::Extensions;
use crate::frame::{HANDSHAKE_FRAME, IK_HANDSHAKE_FRAME, Inbox, RECORD_FRAME, push_frame};
use crate::hello::{Hello, HelloError};
use crate::ik::{IkClientPayload, IkPayloadError};
use crate::noise::{Side, handshake, handshake_ik_responder};
use crate::preamble::{MAGIC, VERSION_IK, device_preamble, refusal};
use crate::record::{Accept, AcceptKind, Close, CloseCode, MAX_DATA, Record, Ticket};
use crate::replay::{ReplayKey, ReplayRejection, SharedReplayCache};
use crate::static_key::StaticKey;

/// Message 1's frame length: `e` alone.
const MESSAGE1: usize = 32;

/// What a machine needs to answer sealed sessions through one relay.
#[derive(Debug, Clone)]
pub struct MachineConfig {
    /// The machine's static key, signed by its identity key.
    pub static_key: StaticKey,
    /// The machine's id.
    pub machine: MachineId,
    /// The host of `OPENSECOND_RELAY`, in the host normal form for `https`.
    pub relay_host: Host,
    /// The sealed versions it speaks, ascending.
    pub speaks: Vec<u8>,
}

/// What the driver decides about a device whose hello passed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// `accept`, with the session's kind and, for a device session, its relay ticket.
    Accept {
        /// A paired device's session, or a pairing session.
        kind: AcceptKind,
        /// The ticket to give the device.
        ticket: Option<Ticket>,
    },
    /// `close` in place of `accept`: `busy` or `not-paired`.
    Refuse(CloseCode),
}

/// What [`Machine::receive`] found that the driver must act on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineEvent {
    /// The device offered a version this machine doesn't speak: the refusal is in the output.
    /// The driver marks the stream `declined`, writes the output and ends the stream.
    Declined,
    /// Message 3 passed: decide with [`Machine::decide`].
    Hello {
        /// The device's identity key.
        device: PublicKey,
        /// The session's handshake hash `h`, which pairing binds to.
        handshake_hash: [u8; 32],
    },
    /// Early-data bytes carried in flight 1 of a `Noise_IK` handshake. Delivered only after
    /// [`Machine::decide`] accepts a device session; `rejected` marks replay or window failures
    /// so the driver fails closed without executing the payload.
    EarlyData0Rtt {
        /// Raw decrypted early-data bytes.
        data: Vec<u8>,
        /// Non-`None` when the replay cache rejected this flight-1 attempt.
        rejected: Option<ReplayRejection>,
    },
    /// Bytes of the inner stream.
    Data(Vec<u8>),
    /// The answer to a `ping`.
    Pong([u8; 8]),
    /// The device closed the session.
    Closed(Close),
}

/// Why a machine's session failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum MachineError {
    /// Nothing to encrypt with, or a handshake message that fails: the driver resets the
    /// stream, with no record.
    #[error("the sealed handshake failed, or a record didn't decrypt")]
    Cut,
    /// The device's static statement didn't pass: `close` with `statement` is in the output.
    #[error("the device's static statement doesn't pass")]
    Statement,
    /// A broken rule in a session that stands: `close` with `protocol` is in the output.
    #[error("the device broke the sealed protocol")]
    Protocol,
    /// A `Noise_IK` flight-1 replay or timestamp rejection (stream reset without admitting).
    #[error("the Noise_IK flight-1 attempt was rejected: {0}")]
    Replay(ReplayRejection),
}

#[derive(Debug)]
enum State {
    Preamble,
    Message1,
    Message3,
    Deciding,
    Open(AcceptKind),
    Closed,
}

/// A machine's sealed session on one stream.
#[derive(Debug)]
pub struct Machine {
    config: MachineConfig,
    state: State,
    handshake: Option<Box<HandshakeState>>,
    cipher: Option<Cipher>,
    inbox: Inbox,
    output: Vec<u8>,
    events: VecDeque<MachineEvent>,
    early: Vec<Vec<u8>>,
    early_bytes: usize,
    ik_early: Option<(Vec<u8>, Option<ReplayRejection>)>,
    ik_replay_rejected: Option<ReplayRejection>,
    replay_cache: Option<SharedReplayCache>,
    handshake_hash: Option<[u8; 32]>,
    device: Option<PublicKey>,
    fixed_ephemeral: Option<[u8; 32]>,
    hello: Vec<u8>,
    version: u8,
}

impl Machine {
    /// A machine's side of a new stream, waiting for the device's preamble.
    #[must_use]
    pub fn new(config: MachineConfig) -> Self {
        Self::start_with_replay(config, None, None)
    }

    /// A machine's side of a new stream with a shared anti-replay cache for `Noise_IK` 0-RTT.
    #[must_use]
    pub fn with_replay_cache(config: MachineConfig, replay_cache: SharedReplayCache) -> Self {
        Self::start_with_replay(config, Some(replay_cache), None)
    }

    #[cfg(test)]
    pub(crate) fn start(config: MachineConfig, fixed_ephemeral: Option<[u8; 32]>) -> Self {
        Self::start_with_replay(config, None, fixed_ephemeral)
    }

    pub(crate) fn start_with_replay(
        config: MachineConfig,
        replay_cache: Option<SharedReplayCache>,
        fixed_ephemeral: Option<[u8; 32]>,
    ) -> Self {
        Self {
            hello: config.static_key.hello(Extensions::new()).encode(),
            version: 0,
            config,
            state: State::Preamble,
            handshake: None,
            cipher: None,
            inbox: Inbox::default(),
            output: Vec::new(),
            events: VecDeque::new(),
            early: Vec::new(),
            early_bytes: 0,
            ik_early: None,
            ik_replay_rejected: None,
            replay_cache,
            handshake_hash: None,
            device: None,
            fixed_ephemeral,
        }
    }

    /// The bytes to write to the stream now.
    pub fn take_output(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.output)
    }

    /// The next event, if any.
    pub fn poll_event(&mut self) -> Option<MachineEvent> {
        self.events.pop_front()
    }

    /// The handshake hash `h`, once message 3 has passed.
    #[must_use]
    pub const fn handshake_hash(&self) -> Option<[u8; 32]> {
        self.handshake_hash
    }

    /// The device's identity key, once message 3 has passed.
    #[must_use]
    pub const fn device(&self) -> Option<PublicKey> {
        self.device
    }

    /// Whether message 1 has been read (the driver's 5 s deadline ends then).
    #[must_use]
    pub const fn has_message1(&self) -> bool {
        !matches!(self.state, State::Preamble | State::Message1)
    }

    /// Whether message 3 has been read (the driver's 10 s deadline ends then).
    #[must_use]
    pub const fn has_message3(&self) -> bool {
        matches!(self.state, State::Deciding | State::Open(_)) || self.handshake_hash.is_some()
    }

    /// The anti-replay rejection recorded for flight 1's `Noise_IK` early data, if any.
    #[must_use]
    pub const fn early_data_replay_rejected(&self) -> Option<ReplayRejection> {
        self.ik_replay_rejected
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
    /// [`MachineError`] when the session fails; the driver writes any output (a `close`), then
    /// ends the stream ([`MachineError::Cut`]: resets it).
    pub fn receive(&mut self, bytes: &[u8], now: UnixMillis) -> Result<(), MachineError> {
        if matches!(self.state, State::Closed) {
            return Ok(());
        }
        self.inbox.push(bytes);
        let result = self.step(now);
        if let Err(error) = result {
            self.state = State::Closed;
            self.inbox.clear();
            self.early.clear();
            self.ik_early = None;
            self.ik_replay_rejected = None;
            if matches!(error, MachineError::Cut | MachineError::Replay(_)) {
                self.output.clear();
            }
        }
        result
    }

    fn step(&mut self, now: UnixMillis) -> Result<(), MachineError> {
        loop {
            match self.state {
                State::Preamble => {
                    let Some(head) = self.inbox.take(5) else {
                        return Ok(());
                    };
                    if head[..4] != MAGIC {
                        return Err(MachineError::Cut);
                    }
                    let version = head[4];
                    if !self.config.speaks.contains(&version) {
                        self.output = refusal(&self.config.speaks);
                        self.events.push_back(MachineEvent::Declined);
                        self.state = State::Closed;
                        self.inbox.clear();
                        return Ok(());
                    }
                    self.version = version;
                    self.state = State::Message1;
                }
                State::Message1 => {
                    let range = if self.version == VERSION_IK {
                        &IK_HANDSHAKE_FRAME
                    } else {
                        &HANDSHAKE_FRAME
                    };
                    let frame = self.inbox.frame(range).map_err(|_| MachineError::Cut)?;
                    let Some(frame) = frame else {
                        return Ok(());
                    };
                    if self.version == VERSION_IK {
                        self.read_ik_message1(&frame, now)?;
                    } else {
                        self.read_message1(&frame)?;
                    }
                }
                State::Message3 => {
                    let frame = self
                        .inbox
                        .frame(&HANDSHAKE_FRAME)
                        .map_err(|_| MachineError::Cut)?;
                    let Some(frame) = frame else {
                        return Ok(());
                    };
                    self.read_message3(&frame, now)?;
                }
                State::Deciding | State::Open(_) => {
                    let frame = self
                        .inbox
                        .frame(&RECORD_FRAME)
                        .map_err(|_| MachineError::Cut)?;
                    let Some(frame) = frame else {
                        return Ok(());
                    };
                    self.read_record(&frame)?;
                }
                State::Closed => return Ok(()),
            }
        }
    }

    fn read_message1(&mut self, frame: &[u8]) -> Result<(), MachineError> {
        if frame.len() != MESSAGE1 {
            return Err(MachineError::Cut);
        }
        let prologue = sealed_prologue(&self.config.machine, &self.config.relay_host);
        let mut state = handshake(
            Side::Responder,
            &prologue,
            self.config.static_key.secret(),
            self.fixed_ephemeral.as_ref(),
        )
        .map_err(|_| MachineError::Cut)?;
        let mut payload = [0_u8; 64];
        state
            .read_message(frame, &mut payload)
            .map_err(|_| MachineError::Cut)?;
        let mut message = vec![0_u8; self.hello.len() + 160];
        let length = state
            .write_message(&self.hello, &mut message)
            .map_err(|_| MachineError::Cut)?;
        // The preamble goes out with message 2, so a stream refused at message 1 gets nothing.
        self.output
            .extend_from_slice(&device_preamble(self.version));
        push_frame(&message[..length], &mut self.output);
        self.handshake = Some(Box::new(state));
        self.state = State::Message3;
        Ok(())
    }

    fn read_ik_message1(&mut self, frame: &[u8], now: UnixMillis) -> Result<(), MachineError> {
        let Some((ephemeral_public, _)) = frame.split_first_chunk::<32>() else {
            return Err(MachineError::Cut);
        };
        if frame.len() < 96 {
            return Err(MachineError::Cut);
        }
        let prologue = sealed_prologue(&self.config.machine, &self.config.relay_host);
        let mut state = handshake_ik_responder(
            &prologue,
            self.config.static_key.secret(),
            self.fixed_ephemeral.as_ref(),
        )
        .map_err(|_| MachineError::Cut)?;
        let mut payload = vec![0_u8; frame.len()];
        let length = state
            .read_message(frame, &mut payload)
            .map_err(|_| MachineError::Cut)?;
        let client_static: [u8; 32] = state
            .get_remote_static()
            .and_then(|key| key.try_into().ok())
            .ok_or(MachineError::Cut)?;
        let ik_payload = match IkClientPayload::parse(&payload[..length]) {
            Ok(parsed) => parsed,
            Err(
                IkPayloadError::Length
                | IkPayloadError::EarlyDataTooLarge
                | IkPayloadError::Hello(HelloError::Extensions(_) | HelloError::Length),
            ) => {
                self.finish_ik_flight2(state, now)?;
                return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
            }
            Err(
                IkPayloadError::Timestamp
                | IkPayloadError::Hello(HelloError::Key | HelloError::Expires),
            ) => {
                self.finish_ik_flight2(state, now)?;
                return Err(self.refuse_now(CloseCode::Statement, MachineError::Statement));
            }
        };
        if ik_payload
            .hello
            .check(Role::Device, &client_static, now)
            .is_err()
        {
            self.finish_ik_flight2(state, now)?;
            return Err(self.refuse_now(CloseCode::Statement, MachineError::Statement));
        }
        let replay_result = match &self.replay_cache {
            Some(cache) => cache.check_and_record(
                ReplayKey {
                    client_static,
                    ephemeral_public: *ephemeral_public,
                },
                ik_payload.client_time,
                now,
            ),
            None => Err(ReplayRejection::Unconfigured),
        };
        if ik_payload.early_data.is_empty()
            && let Err(rejection) = replay_result
        {
            return Err(MachineError::Replay(rejection));
        }
        let hash = self.finish_ik_flight2(state, now)?;
        if !ik_payload.early_data.is_empty() {
            let rejected = replay_result.err();
            self.ik_replay_rejected = rejected;
            self.ik_early = Some((ik_payload.early_data, rejected));
        }
        self.device = Some(ik_payload.hello.identity);
        self.handshake_hash = Some(hash);
        self.state = State::Deciding;
        self.events.push_back(MachineEvent::Hello {
            device: ik_payload.hello.identity,
            handshake_hash: hash,
        });
        Ok(())
    }

    fn finish_ik_flight2(
        &mut self,
        mut state: HandshakeState,
        now: UnixMillis,
    ) -> Result<[u8; 32], MachineError> {
        let mut message = vec![0_u8; self.hello.len() + 160];
        let length = state
            .write_message(&self.hello, &mut message)
            .map_err(|_| MachineError::Cut)?;
        self.output
            .extend_from_slice(&device_preamble(self.version));
        push_frame(&message[..length], &mut self.output);
        let hash: [u8; 32] = state
            .get_handshake_hash()
            .try_into()
            .map_err(|_| MachineError::Cut)?;
        let transport = state.into_transport_mode().map_err(|_| MachineError::Cut)?;
        self.cipher = Some(Cipher::new(transport, now));
        Ok(hash)
    }

    fn read_message3(&mut self, frame: &[u8], now: UnixMillis) -> Result<(), MachineError> {
        let mut state = self.handshake.take().ok_or(MachineError::Cut)?;
        let mut payload = vec![0_u8; frame.len()];
        let length = state
            .read_message(frame, &mut payload)
            .map_err(|_| MachineError::Cut)?;
        let remote: [u8; 32] = state
            .get_remote_static()
            .and_then(|key| key.try_into().ok())
            .ok_or(MachineError::Cut)?;
        let hash: [u8; 32] = state
            .get_handshake_hash()
            .try_into()
            .map_err(|_| MachineError::Cut)?;
        let transport = state.into_transport_mode().map_err(|_| MachineError::Cut)?;
        self.cipher = Some(Cipher::new(transport, now));
        self.handshake_hash = Some(hash);
        let hello = match Hello::parse(&payload[..length]) {
            Ok(hello) => hello,
            Err(HelloError::Extensions(_) | HelloError::Length) => {
                return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
            }
            Err(HelloError::Key | HelloError::Expires) => {
                return Err(self.refuse_now(CloseCode::Statement, MachineError::Statement));
            }
        };
        if hello.check(Role::Device, &remote, now).is_err() {
            return Err(self.refuse_now(CloseCode::Statement, MachineError::Statement));
        }
        self.device = Some(hello.identity);
        self.state = State::Deciding;
        self.events.push_back(MachineEvent::Hello {
            device: hello.identity,
            handshake_hash: hash,
        });
        Ok(())
    }

    fn refuse_now(&mut self, code: CloseCode, error: MachineError) -> MachineError {
        self.seal(&Record::Close(Close::new(code, "")))
            .unwrap_or(());
        error
    }

    fn read_record(&mut self, frame: &[u8]) -> Result<(), MachineError> {
        let cipher = self.cipher.as_mut().ok_or(MachineError::Cut)?;
        let record = match cipher.open(frame) {
            Ok(record) => record,
            Err(OpenError::Decrypt) => return Err(MachineError::Cut),
            Err(OpenError::Record(_)) => {
                return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
            }
        };
        if matches!(self.state, State::Deciding) {
            // Early data: held, unread, until the decision.
            self.early_bytes += frame.len() + 2;
            if self.early_bytes > EARLY_DATA {
                return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
            }
            match record {
                Record::Data(bytes) => self.early.push(bytes),
                Record::Close(close) => {
                    self.events.push_back(MachineEvent::Closed(close));
                    self.state = State::Closed;
                }
                Record::Rekey | Record::Padding | Record::Ignored(_) | Record::Ping(_) => {}
                Record::Accept(_) | Record::Pong(_) => {
                    return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
                }
            }
            return Ok(());
        }
        match record {
            Record::Data(bytes) => self.events.push_back(MachineEvent::Data(bytes)),
            Record::Ping(bytes) => self.seal(&Record::Pong(bytes))?,
            Record::Pong(bytes) => self.events.push_back(MachineEvent::Pong(bytes)),
            Record::Close(close) => {
                self.events.push_back(MachineEvent::Closed(close));
                self.state = State::Closed;
                self.inbox.clear();
            }
            Record::Rekey | Record::Padding | Record::Ignored(_) => {}
            Record::Accept(_) => {
                return Err(self.refuse_now(CloseCode::Protocol, MachineError::Protocol));
            }
        }
        Ok(())
    }

    fn seal(&mut self, record: &Record) -> Result<(), MachineError> {
        let cipher = self.cipher.as_mut().ok_or(MachineError::Cut)?;
        cipher
            .seal(record, &mut self.output)
            .map_err(|_| MachineError::Protocol)
    }

    /// Answers a device whose hello passed: `accept` or `close`. Early data is handed over, as
    /// [`MachineEvent::Data`], only when a device session opens; otherwise it is dropped unread.
    ///
    /// # Errors
    ///
    /// [`MachineError::Protocol`] when no decision is due (no hello passed, or one was made).
    pub fn decide(&mut self, decision: Decision) -> Result<(), MachineError> {
        if !matches!(self.state, State::Deciding) {
            return Err(MachineError::Protocol);
        }
        let early = std::mem::take(&mut self.early);
        let ik_early = self.ik_early.take();
        match decision {
            Decision::Accept { kind, ticket } => {
                self.seal(&Record::Accept(Accept {
                    kind,
                    ticket,
                    other: Extensions::new(),
                }))?;
                self.state = State::Open(kind);
                if kind == AcceptKind::Device {
                    if let Some((data, rejected)) = ik_early {
                        self.events
                            .push_back(MachineEvent::EarlyData0Rtt { data, rejected });
                    }
                    self.events
                        .extend(early.into_iter().map(MachineEvent::Data));
                }
            }
            Decision::Refuse(code) => {
                self.seal(&Record::Close(Close::new(code, "")))?;
                self.state = State::Closed;
                self.inbox.clear();
            }
        }
        Ok(())
    }

    /// A pairing session that paired becomes the new row's device session.
    pub fn paired(&mut self) {
        if matches!(self.state, State::Open(AcceptKind::Pairing)) {
            self.state = State::Open(AcceptKind::Device);
        }
    }

    /// Sends bytes of the inner stream, in `data` records of at most 16,381 bytes.
    ///
    /// # Errors
    ///
    /// [`MachineError::Protocol`] when the session can't seal any more (it must close with
    /// `lifetime` long before).
    pub fn send(&mut self, bytes: &[u8]) -> Result<(), MachineError> {
        if !matches!(self.state, State::Open(_)) {
            return Ok(());
        }
        for chunk in bytes.chunks(MAX_DATA) {
            self.seal(&Record::Data(chunk.to_vec()))?;
        }
        Ok(())
    }

    /// Rekeys when an hour has passed since the last rekey and records were sent since.
    ///
    /// # Errors
    ///
    /// [`MachineError::Protocol`] when the session can't seal any more.
    pub fn tick(&mut self, now: UnixMillis) -> Result<(), MachineError> {
        if !matches!(self.state, State::Open(_)) {
            return Ok(());
        }
        let Some(cipher) = self.cipher.as_mut() else {
            return Ok(());
        };
        cipher
            .tick(now, &mut self.output)
            .map_err(|_| MachineError::Protocol)
    }

    /// Closes the session with `code` (`signed-out`, `lifetime`, `pairing-over`, `going-away`,
    /// `normal`): the driver writes the output, then ends the stream with a FIN.
    pub fn close(&mut self, code: CloseCode, reason: &str) {
        if self.cipher.is_some() && !matches!(self.state, State::Closed) {
            self.seal(&Record::Close(Close::new(code, reason)))
                .unwrap_or(());
        }
        self.state = State::Closed;
        self.early.clear();
        self.ik_early = None;
        self.ik_replay_rejected = None;
    }

    /// Replaces the hello message 2 carries (the vectors' refused hellos).
    #[cfg(test)]
    pub(crate) fn set_hello(&mut self, hello: Vec<u8>) {
        self.hello = hello;
    }
}
