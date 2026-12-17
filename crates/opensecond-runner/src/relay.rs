//! A runner on a computer that joined a Home as a Device: it reaches the Home only through the
//! relay, in sealed sessions (`docs/sealed.md`), as that computer.
//!
//! - [`join`] pairs it in a pairing session with no code: the computer's account token goes
//!   to the Home inside the session, and the Home asks the account directory whether this
//!   computer (the id of its machine key, the session's identity key) is a Device that joined
//!   it. The answer is the runner's name and token, as `pair` gets them.
//! - [`Tunnel`] then carries everything the runner sends its server: it listens on loopback,
//!   and each connection made to it goes to the Home as it is, on an inner stream of a device
//!   session. The runner's own code is unchanged: its server is the tunnel's address, and its
//!   events, samples and own connection (a WebSocket) go through it.
//!
//! The machine key is read from its file each time a session opens and never written by the
//! runner. A session's static key is made anew for each session, at most a day old.

use std::io::{self, Read as _, Write as _};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use opensecond_api::runner::pairing::PairedRunner;
use opensecond_api::sealed::{AccountJoin, JoiningRunner};
use opensecond_client::transport::sealed::{
    MemoryTickets, PairError, SealedConfig, SessionState, StaticKey,
};
use opensecond_client::transport::{RelayDial, Sealed, Timeouts};
use opensecond_identity::{PublicKey, Role, SECRET_KEY_LEN, SecretKey, UnixMillis};

/// How long a join may take.
const JOIN_WAIT: Duration = Duration::from_secs(60);
/// How long opening a session may take before a connection through it is dropped.
const OPEN_WAIT: Duration = Duration::from_secs(20);
/// A session that failed to open isn't tried again sooner than this, so a Home that refuses
/// isn't asked in a loop.
const RETRY_AFTER: Duration = Duration::from_secs(5);

/// Where the Home is and who this computer is: the settings' `relay`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelayRoute {
    /// The Home's relay route, `wss://<relay domain>/v1/sealed/<home id>`.
    pub url: String,
    /// The Home's identity key, pinned: the session's machine must prove it.
    pub home_key: PublicKey,
    /// The file holding this computer's machine key (32 bytes), the one linked to the account
    /// as a Device of the Home.
    pub machine_key: PathBuf,
}

/// Why the relay route can't be used, in words for a person.
#[derive(Debug, thiserror::Error)]
#[error("{0}")]
pub struct RelayError(pub String);

impl RelayRoute {
    /// The route of `url`, `home_key` (base64url) and `machine_key`, checked.
    ///
    /// # Errors
    /// A route that isn't a relay route, or a key that doesn't read.
    pub fn new(url: &str, home_key: &str, machine_key: PathBuf) -> Result<Self, RelayError> {
        let home_key: PublicKey = home_key
            .trim()
            .parse()
            .map_err(|_| RelayError(format!("the Home's key {home_key:?} isn't a key")))?;
        let url = url.trim().to_owned();
        dial(&url)?;
        Ok(Self {
            url,
            home_key,
            machine_key,
        })
    }

    /// This computer's machine key.
    fn identity(&self) -> Result<SecretKey, RelayError> {
        read_key(&self.machine_key)
    }

    /// A new static key for a session.
    fn static_key(&self) -> Result<StaticKey, RelayError> {
        let now = UnixMillis::try_from(SystemTime::now())
            .map_err(|_| RelayError("the system clock is out of range".to_owned()))?;
        StaticKey::generate(&self.identity()?, Role::Device, now)
            .map_err(|_| RelayError("no randomness for a session".to_owned()))
    }

    fn open(&self, config: SealedConfig) -> Result<Sealed<RelayDial>, RelayError> {
        Sealed::open(
            dial(&self.url)?,
            config.with_pinned(self.home_key),
            Arc::new(MemoryTickets::new()),
        )
        .map_err(|error| RelayError(format!("cannot reach the Home through the relay: {error}")))
    }
}

/// The dialler for `url`: TLS for a `wss://` route; plain WebSocket only on this computer
/// (a relay on loopback, as tests run one).
fn dial(url: &str) -> Result<RelayDial, RelayError> {
    let dialled = if url.starts_with("ws://") {
        RelayDial::plaintext_loopback(url)
    } else {
        RelayDial::new(url)
    };
    dialled.map_err(|error| RelayError(format!("{url:?} isn't a relay route: {error}")))
}

/// Reads a machine key file: 32 bytes.
fn read_key(path: &Path) -> Result<SecretKey, RelayError> {
    let mut file = std::fs::File::open(path)
        .map_err(|e| RelayError(format!("cannot read {}: {e}", path.display())))?;
    let mut seed = [0_u8; SECRET_KEY_LEN];
    file.read_exact(&mut seed)
        .map_err(|_| RelayError(format!("{} isn't a machine key", path.display())))?;
    let mut rest = [0_u8; 1];
    if file.read(&mut rest).unwrap_or(0) != 0 {
        return Err(RelayError(format!(
            "{} isn't a machine key",
            path.display()
        )));
    }
    let key = SecretKey::from_bytes(&seed);
    seed.fill(0);
    Ok(key)
}

/// What a join asks for.
#[derive(Clone)]
pub struct JoinAsk {
    /// The account token, which only the Home sees.
    pub account_token: String,
    /// The computer's name in the Home's device list.
    pub device_name: String,
    /// The runner's name to ask for.
    pub runner_name: String,
    /// Where the machine is, in words.
    pub place: Option<String>,
}

// Its `Debug` leaves the token out.
impl std::fmt::Debug for JoinAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JoinAsk")
            .field("device_name", &self.device_name)
            .field("runner_name", &self.runner_name)
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

/// Joins the Home at `route` as a Device, pairing this runner: its name and token. Blocking.
///
/// # Errors
/// The relay or the Home can't be reached, or the Home refused (its sentence says why).
pub fn join(route: &RelayRoute, ask: &JoinAsk) -> Result<PairedRunner, RelayError> {
    let session = route.open(SealedConfig::pairing(route.static_key()?))?;
    let join = AccountJoin {
        account_token: ask.account_token.clone(),
        install: None,
        name: ask.device_name.clone(),
        model: std::env::consts::OS.to_owned(),
        platform: None,
        runner: Some(JoiningRunner {
            name: ask.runner_name.clone(),
            place: ask.place.clone(),
            platform: std::env::consts::OS.to_owned(),
            version: crate::version().to_owned(),
        }),
    };
    let timeouts = Timeouts::default()
        .with_connect(OPEN_WAIT)
        .with_total(JOIN_WAIT);
    let joined = session.join_account(&join, timeouts);
    session.close();
    match joined {
        Ok(answer) => answer
            .runner
            .ok_or_else(|| RelayError("the Home paired no runner".to_owned())),
        Err(PairError::Refused(refusal)) => Err(RelayError(refusal.error)),
        Err(PairError::NotPairing) => Err(RelayError(
            "the Home didn't take a join: is it linked to your account?".to_owned(),
        )),
        Err(error) => Err(RelayError(format!("joining the Home failed: {error}"))),
    }
}

/// The current device session, opened when first needed and again once it has closed or its
/// successor is due.
struct Sessions {
    route: RelayRoute,
    current: Mutex<Current>,
}

#[derive(Default)]
struct Current {
    session: Option<Arc<Sealed<RelayDial>>>,
    failed_at: Option<Instant>,
    said: bool,
}

impl Sessions {
    fn session(&self) -> Option<Arc<Sealed<RelayDial>>> {
        let mut current = self.current.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(session) = &current.session {
            let closed = matches!(session.state(), SessionState::Closed(_));
            if !closed && !session.wants_successor() {
                return Some(Arc::clone(session));
            }
            if !closed {
                session.close_when_idle();
            }
            current.session = None;
        }
        if current
            .failed_at
            .is_some_and(|at| at.elapsed() < RETRY_AFTER)
        {
            return None;
        }
        let opened = self
            .route
            .static_key()
            .and_then(|key| self.route.open(SealedConfig::device(key)));
        match opened {
            Ok(session) => {
                let session = Arc::new(session);
                current.session = Some(Arc::clone(&session));
                current.failed_at = None;
                if current.said {
                    tracing::info!("the Home is reached through the relay again");
                    current.said = false;
                }
                Some(session)
            }
            Err(error) => {
                if !current.said {
                    tracing::warn!("{error}; trying again");
                    current.said = true;
                }
                current.failed_at = Some(Instant::now());
                None
            }
        }
    }
}

/// The runner's way to its Home through the relay: a listener on loopback whose connections
/// each go to the Home on an inner stream of a device session.
#[derive(Debug)]
pub struct Tunnel {
    address: SocketAddr,
}

impl Tunnel {
    /// Starts listening on loopback, on a port the system picks, and serves connections on
    /// threads of their own for as long as the process runs.
    ///
    /// # Errors
    /// The listener can't be made.
    pub fn start(route: RelayRoute) -> Result<Self, RelayError> {
        // The machine key must be readable before anything is served.
        route.identity()?;
        let listener = TcpListener::bind(("127.0.0.1", 0))
            .map_err(|e| RelayError(format!("cannot listen on loopback: {e}")))?;
        let address = listener
            .local_addr()
            .map_err(|e| RelayError(format!("cannot listen on loopback: {e}")))?;
        let sessions = Arc::new(Sessions {
            route,
            current: Mutex::new(Current::default()),
        });
        std::thread::Builder::new()
            .name("relay tunnel".to_owned())
            .spawn(move || {
                for connection in listener.incoming() {
                    let Ok(connection) = connection else { continue };
                    let sessions = Arc::clone(&sessions);
                    let spawned = std::thread::Builder::new()
                        .name("relay stream".to_owned())
                        .spawn(move || carry(&connection, &sessions));
                    if let Err(error) = spawned {
                        tracing::warn!("a connection to the Home wasn't carried: {error}");
                    }
                }
            })
            .map_err(|e| RelayError(format!("cannot start the tunnel: {e}")))?;
        Ok(Self { address })
    }

    /// The address the runner uses as its server's: `http://127.0.0.1:<port>`.
    #[must_use]
    pub fn server(&self) -> String {
        format!("http://{}", self.address)
    }
}

/// Carries one loopback connection to the Home and back, until either side ends.
fn carry(connection: &TcpStream, sessions: &Sessions) {
    drop(connection.set_nodelay(true));
    let Some(session) = sessions.session() else {
        drop(connection.shutdown(Shutdown::Both));
        return;
    };
    let Ok(stream) = session.tunnel().map(Arc::new) else {
        drop(connection.shutdown(Shutdown::Both));
        return;
    };
    let Ok(reading) = connection.try_clone() else {
        stream.close();
        return;
    };
    let up = {
        let stream = Arc::clone(&stream);
        std::thread::Builder::new()
            .name("relay stream up".to_owned())
            .spawn(move || {
                let mut reading = reading;
                drop(io::copy(&mut reading, &mut &*stream));
                // The runner ended its side: nothing more goes to the Home on this stream.
                stream.close();
            })
    };
    let mut writing = connection;
    let mut buffer = [0_u8; 16 * 1024];
    loop {
        match (&*stream).read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => {
                if writing.write_all(&buffer[..read]).is_err() {
                    break;
                }
            }
        }
    }
    stream.close();
    drop(writing.shutdown(Shutdown::Both));
    if let Ok(up) = up {
        drop(up.join());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_route_needs_a_relay_url_and_a_key() {
        let key = SecretKey::from_bytes(&[4; 32]).public_key().to_string();
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("machine.key");
        assert!(RelayRoute::new("https://relay.example/v1/sealed/x", &key, file.clone()).is_err());
        assert!(
            RelayRoute::new("wss://relay.example/v1/sealed/x", "not a key", file.clone()).is_err()
        );
        let id = SecretKey::from_bytes(&[4; 32]).machine_id();
        let route = RelayRoute::new(
            &format!("wss://relay.example/v1/sealed/{id}"),
            &key,
            file.clone(),
        )
        .unwrap();
        // The key file is read when it is used.
        assert!(route.identity().is_err());
        std::fs::write(&file, [9_u8; 32]).unwrap();
        assert_eq!(
            route.identity().unwrap().machine_id(),
            SecretKey::from_bytes(&[9; 32]).machine_id()
        );
        std::fs::write(&file, [9_u8; 33]).unwrap();
        assert!(route.identity().is_err(), "a key file is 32 bytes");
    }

    #[test]
    fn a_join_ask_keeps_its_token_out_of_debug() {
        let ask = JoinAsk {
            account_token: "secret-token".to_owned(),
            device_name: "Laptop".to_owned(),
            runner_name: "laptop".to_owned(),
            place: None,
        };
        assert!(!format!("{ask:?}").contains("secret-token"));
    }
}
