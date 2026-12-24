//! Sealed sessions, version 1 (`docs/sealed.md`): one Noise session between a device and a
//! machine, carrying the device's requests through a relay that can't read or change them.
//!
//! This crate does no I/O. Each side is a state machine over bytes:
//!
//! - [`Device`], the initiator, and [`Machine`], the responder, run the preambles, the
//!   `Noise_XX_25519_ChaChaPoly_SHA256` handshake (on snow, with a 25519 that refuses an
//!   all-zero key agreement), the hellos and their static statements, and then the records:
//!   `accept`, `data`, `ping` and `pong`, `rekey`, `close`.
//! - [`StaticKey`] is a side's X25519 static key and its statement, signed by its identity key.
//! - [`cpace`] and [`pairing`] are the pairing exchange of a pairing session: four CPace slots on
//!   ristretto255, bound to the session's handshake hash, so the code is never sent.
//!
//! The drivers (opensecond-client's `Sealed<D: Dial>`, opensecond-server's `Sealed<L: Listener>`)
//! own the byte streams, the deadlines and the inner yamux.
//!
//! ```
//! use opensecond_identity::{Host, Role, Scheme, SecretKey, UnixMillis};
//! use opensecond_sealed::{
//!     AcceptKind, Decision, Device, DeviceConfig, DeviceEvent, Machine, MachineConfig,
//!     MachineEvent, StaticKey,
//! };
//!
//! let now = UnixMillis::new(1_795_561_073_000)?;
//! let machine_key = SecretKey::from_bytes(&[1; 32]);
//! let device_key = SecretKey::from_bytes(&[2; 32]);
//! let host = Host::normalize("relay.example", Scheme::Https)?;
//! let mut machine = Machine::new(MachineConfig {
//!     static_key: StaticKey::generate(&machine_key, Role::Machine, now)?,
//!     machine: machine_key.machine_id(),
//!     relay_host: host.clone(),
//!     speaks: vec![1],
//! });
//! let mut device = Device::new(
//!     DeviceConfig {
//!         static_key: StaticKey::generate(&device_key, Role::Device, now)?,
//!         machine: machine_key.machine_id(),
//!         relay_host: host,
//!         pinned: Some(machine_key.public_key()),
//!         version: 1,
//!     },
//!     now,
//! )?;
//! machine.receive(&device.take_output(), now)?; // preamble, message 1
//! device.receive(&machine.take_output(), now)?; // preamble, message 2
//! device.send(b"GET /api/state HTTP/1.1\r\n\r\n")?; // early data, after message 3
//! machine.receive(&device.take_output(), now)?; // message 3, early data
//! let Some(MachineEvent::Hello { device: key, .. }) = machine.poll_event() else {
//!     panic!("a hello");
//! };
//! assert_eq!(key, device_key.public_key());
//! machine.decide(Decision::Accept { kind: AcceptKind::Device, ticket: None })?;
//! assert!(matches!(machine.poll_event(), Some(MachineEvent::Data(_))));
//! device.receive(&machine.take_output(), now)?;
//! assert!(matches!(device.poll_event(), Some(DeviceEvent::Accepted { kind: AcceptKind::Device, .. })));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

mod cipher;
pub mod cpace;
mod device;
mod extensions;
mod frame;
mod hello;
mod ik;
mod machine;
mod noise;
pub mod pairing;
pub mod preamble;
mod record;
mod replay;
mod static_key;

#[cfg(test)]
mod tests;
#[cfg(test)]
mod vectors;

pub use cipher::{REKEY_EVERY, REKEY_RECORDS};
pub use device::{
    Device, DeviceConfig, DeviceError, DeviceEvent, DeviceFailure, EARLY_DATA, IkDeviceConfig,
};
pub use extensions::{Extension, Extensions, MalformedExtensions};
pub use frame::{FrameError, HANDSHAKE_FRAME, IK_HANDSHAKE_FRAME, RECORD_FRAME};
pub use hello::{HELLO_LEN, Hello, HelloError, StatementError};
pub use ik::{IkClientPayload, IkPayloadError};
pub use machine::{Decision, Machine, MachineConfig, MachineError, MachineEvent};
pub use noise::{PROTOCOL, PROTOCOL_IK};
pub use record::{
    Accept, AcceptKind, Close, CloseCode, MAX_DATA, MAX_PLAINTEXT, MAX_REASON, Record, RecordError,
    TICKET_EXTENSION, Ticket,
};
pub use replay::{
    DEFAULT_MAX_FUTURE_MS, DEFAULT_MAX_PAST_MS, DEFAULT_REPLAY_CAPACITY, ReplayCache, ReplayConfig,
    ReplayKey, ReplayRejection, SharedReplayCache,
};
pub use static_key::{RENEW_AFTER, RandomError, StaticKey};
