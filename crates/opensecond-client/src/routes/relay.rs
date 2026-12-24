//! The relay route's check: it answers when its sealed session opens, the handshake passed and
//! the machine's `accept` came (`docs/connect.md`, "The race"). The session is kept for the
//! requests that follow, as the route's transport.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Instant, SystemTime};

use opensecond_identity::{PublicKey, Role, SecretKey, UnixMillis};
use opensecond_sealed::{AcceptKind, StaticKey};
use rustls::pki_types::CertificateDer;

use super::dialer::{RouteDialer, RouteFailure};
use super::known::KnownRoute;
use crate::transport::sealed::{SealedConfig, SealedError, TicketStore};
use crate::transport::{RelayDial, Sealed, Transport, TransportError, TransportErrorKind};

/// How the relay's TLS is checked.
#[derive(Debug, Clone)]
pub enum RelayTrust {
    /// The web's roots.
    WebRoots,
    /// A self-hosted relay's own certificate authority.
    Root(CertificateDer<'static>),
    /// No TLS, for a relay on this computer's loopback only (tests, a local relay).
    PlaintextLoopback,
}

/// Opens the relay route's sealed session as a paired device of one machine.
pub struct RelayDialer {
    identity: SecretKey,
    pinned: PublicKey,
    tickets: Arc<dyn TicketStore>,
    trust: RelayTrust,
    floor: Option<u8>,
    statics: Mutex<Option<StaticKey>>,
    machine_static: Mutex<Option<([u8; 32], UnixMillis)>>,
}

impl std::fmt::Debug for RelayDialer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RelayDialer")
            .field("pinned", &self.pinned)
            .field("trust", &self.trust)
            .field("floor", &self.floor)
            .finish_non_exhaustive()
    }
}

impl RelayDialer {
    /// The device whose identity key is `identity`, paired with the machine whose key is
    /// `pinned`: its tickets are kept in `tickets`, and the relay's TLS checked by `trust`.
    #[must_use]
    pub fn new(
        identity: SecretKey,
        pinned: PublicKey,
        tickets: Arc<dyn TicketStore>,
        trust: RelayTrust,
    ) -> Self {
        Self {
            identity,
            pinned,
            tickets,
            trust,
            floor: None,
            statics: Mutex::new(None),
            machine_static: Mutex::new(None),
        }
    }

    /// The highest sealed version the machine has proved it speaks: never offer below it.
    #[must_use]
    pub const fn with_floor(mut self, floor: u8) -> Self {
        self.floor = Some(floor);
        self
    }

    /// The device's static key now: made the first time, and again once it is a day old.
    fn static_key(&self) -> Result<StaticKey, RouteFailure> {
        let now = UnixMillis::try_from(SystemTime::now()).unwrap_or(UnixMillis::MAX);
        let mut current = self.statics.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(key) = current.as_ref().filter(|key| !key.is_due(now)) {
            return Ok(key.clone());
        }
        let key = StaticKey::generate(&self.identity, Role::Device, now)
            .map_err(|_| RouteFailure::Random)?;
        *current = Some(key.clone());
        Ok(key)
    }

    fn dial(&self, url: &str) -> Result<RelayDial, RouteFailure> {
        let dial = match &self.trust {
            RelayTrust::WebRoots => RelayDial::new(url),
            RelayTrust::Root(root) => RelayDial::with_root(url, root.clone()),
            RelayTrust::PlaintextLoopback => RelayDial::plaintext_loopback(url),
        };
        dial.map_err(|error| RouteFailure::Address(error.to_string()))
    }
}

impl RouteDialer for RelayDialer {
    fn check(
        &self,
        route: &KnownRoute,
        deadline: Instant,
    ) -> Result<Arc<dyn Transport>, RouteFailure> {
        let dial = self.dial(&route.url)?;
        let mut config = SealedConfig::device(self.static_key()?).with_pinned(self.pinned);
        let now = UnixMillis::try_from(SystemTime::now()).unwrap_or(UnixMillis::MAX);
        if let Some((key, expires)) = *self
            .machine_static
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            && expires > now
        {
            config = config.with_pinned_static(key);
        }
        if let Some(listed) = &route.sealed {
            config = config.with_listed(listed);
        }
        if let Some(floor) = self.floor {
            config = config.with_floor(floor);
        }
        let session = Sealed::open(dial, config, Arc::clone(&self.tickets))?;
        let left = deadline.saturating_duration_since(Instant::now());
        match session.wait_open(left)? {
            AcceptKind::Device => {
                if let Some(static_pin) = session.machine_static_key() {
                    *self
                        .machine_static
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner) = Some(static_pin);
                }
                Ok(Arc::new(session))
            }
            // The machine has forgotten this device: the relay route is unavailable until it
            // pairs again (the session itself has already closed with `normal`).
            AcceptKind::Pairing => Err(RouteFailure::Transport(
                TransportError::new(SealedError::Forgotten).with_kind(TransportErrorKind::NotSent),
            )),
        }
    }
}
