//! Who is at the other end of a sealed session: the peer every request served in it carries,
//! as its connection info and as a request extension.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use opensecond_core::pairing::Attempt;
use opensecond_core::{DeviceId, PairingCodeId};
use opensecond_identity::{Host, PublicKey, RelayDomain};
use opensecond_sealed::pairing::MachinePairing;
use tokio::sync::mpsc;

use super::early_data::EarlyDataMeta;
use super::registry::Control;

/// The session a request came in: a paired device's, or a pairing session's.
#[derive(Clone, Debug)]
pub struct SealedPeer {
    shared: Arc<Shared>,
    early_data: Option<EarlyDataMeta>,
}

#[derive(Debug)]
struct Shared {
    key: PublicKey,
    handshake_hash: [u8; 32],
    relay: Option<(RelayDomain, Host)>,
    row: Mutex<Option<DeviceId>>,
    pairing: Mutex<Pairing>,
    control: mpsc::UnboundedSender<Control>,
}

/// Where a pairing session's attempt is (`docs/sealed.md`, "Pairing in a sealed session").
#[derive(Debug, Default)]
pub(crate) enum Pairing {
    /// No `start` yet.
    #[default]
    Waiting,
    /// `start` was answered: the slots' keys and the codes they stand for, and the attempt
    /// counted on the wrong-code brake.
    Started {
        exchange: Box<MachinePairing>,
        codes: Vec<PairingCodeId>,
        attempt: Attempt,
    },
    /// The attempt is over (paired, or refused).
    Over,
}

impl SealedPeer {
    pub(crate) fn new(
        key: PublicKey,
        handshake_hash: [u8; 32],
        relay: Option<(RelayDomain, Host)>,
        row: Option<DeviceId>,
        control: mpsc::UnboundedSender<Control>,
    ) -> Self {
        Self {
            shared: Arc::new(Shared {
                key,
                handshake_hash,
                relay,
                row: Mutex::new(row),
                pairing: Mutex::new(Pairing::Waiting),
                control,
            }),
            early_data: None,
        }
    }

    /// Returns a clone of this peer tagged as arriving on a `Noise_IK` 0-RTT early-data stream.
    #[must_use]
    pub(crate) fn with_early_data(&self, meta: EarlyDataMeta) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
            early_data: Some(meta),
        }
    }

    /// Returns the 0-RTT early-data metadata for this stream, if it originated in flight 1.
    #[must_use]
    pub(crate) const fn early_data(&self) -> Option<EarlyDataMeta> {
        self.early_data
    }

    /// A pairing session's peer with no session behind it (what it is told goes nowhere): for
    /// testing the sealed pairing routes on their own.
    #[doc(hidden)]
    #[must_use]
    pub fn detached(key: PublicKey, handshake_hash: [u8; 32]) -> Self {
        let (control, _) = mpsc::unbounded_channel();
        Self::new(key, handshake_hash, None, None, control)
    }

    /// The relay domain of the regional gateway carrying this session, if known.
    pub(crate) fn relay_domain(&self) -> Option<&RelayDomain> {
        self.shared.relay.as_ref().map(|(domain, _)| domain)
    }

    /// The relay host of the regional gateway carrying this session, if known.
    pub(crate) fn relay_host(&self) -> Option<&Host> {
        self.shared.relay.as_ref().map(|(_, host)| host)
    }

    /// The device row whose session this is, or `None` in a pairing session.
    #[must_use]
    pub fn row(&self) -> Option<DeviceId> {
        *self
            .shared
            .row
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The device's identity key, which the handshake authenticated.
    #[must_use]
    pub fn key(&self) -> PublicKey {
        self.shared.key
    }

    /// The session's handshake hash, which pairing binds to.
    #[must_use]
    pub fn handshake_hash(&self) -> [u8; 32] {
        self.shared.handshake_hash
    }

    /// The pairing attempt's state, to read or change.
    pub(crate) fn pairing(&self) -> MutexGuard<'_, Pairing> {
        self.shared
            .pairing
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// The pairing session paired as `row`: requests from now on are that row's.
    pub(crate) fn paired(&self, row: DeviceId) {
        *self
            .shared
            .row
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(row);
        self.shared.control.send(Control::Paired(row)).unwrap_or(());
    }

    /// Tells the session to close with `code`.
    pub(crate) fn close(&self, code: opensecond_sealed::CloseCode) {
        self.shared.control.send(Control::Close(code)).unwrap_or(());
    }
}
