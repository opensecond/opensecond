//! A planned restart without an outage (relay.md, "Handover"): the new process takes the old
//! one's listening socket over a Unix socket (`SCM_RIGHTS`), so connections already queued on it
//! are not reset.
//!
//! The old process listens on the handover socket while it serves. The new one, started with
//! `--takeover`, connects and asks; the old one sends the listening socket, stops accepting,
//! and drains. Tickets are signed statements, so nothing else passes between them.
//!
//! Off Unix there is no handover: `--takeover` binds the address itself, and a restart is a
//! plain one (machines and devices reconnect on their own).

use std::net::TcpListener;
use std::path::{Path, PathBuf};

use opensecond_api::directory::{PromoteError, PromoteRequest};
use opensecond_identity::{MachineId, RelayDomain, UnixMillis};

/// Notification emitted when an account's primary role moves from one machine to another.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PrimaryHandoverNotice {
    /// Machine id of the demoted previous primary.
    pub old_machine_id: MachineId,
    /// Machine id of the newly promoted primary.
    pub new_machine_id: MachineId,
    /// Timestamp covered by the signed handover statement.
    pub time: UnixMillis,
}

/// Verifies a signed primary-role handover statement against `own_relay_domain`, returning
/// `(old_machine_id, new_machine_id)`.
///
/// # Errors
///
/// [`PromoteError`] when the relay domain, key distinctness, or either signature fails
/// verification.
pub fn verify_primary_handover(
    request: &PromoteRequest,
    own_relay_domain: &RelayDomain,
) -> Result<(MachineId, MachineId), PromoteError> {
    request.verify(own_relay_domain)
}

/// The handover failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum HandoverError {
    /// The handover socket couldn't be used.
    #[error("the handover socket {path} failed")]
    Socket {
        /// Its path.
        path: PathBuf,
        /// Why.
        #[source]
        source: std::io::Error,
    },
    /// The old process answered with no socket.
    #[error("the old process sent no listening socket")]
    NoSocket,
    /// No process serves on the handover socket (or, off Unix, there is no handover).
    #[error("no process serves on the handover socket")]
    NoProcess,
    /// Planned restarts hand over only on Unix.
    #[error("planned restarts hand the listening socket over only on Unix")]
    Unsupported,
}

/// A copy of the listening socket, for [`give`].
#[derive(Debug)]
pub struct Handoff(#[cfg(unix)] std::os::fd::OwnedFd);

impl Handoff {
    /// A copy of `listener`'s socket.
    ///
    /// # Errors
    ///
    /// The I/O error when the socket can't be copied.
    #[cfg(unix)]
    pub fn of(listener: &tokio::net::TcpListener) -> std::io::Result<Self> {
        use std::os::fd::AsFd as _;
        Ok(Self(listener.as_fd().try_clone_to_owned()?))
    }

    /// Nothing to copy: off Unix there is no handover.
    ///
    /// # Errors
    ///
    /// None off Unix.
    #[cfg(not(unix))]
    pub fn of(_listener: &tokio::net::TcpListener) -> std::io::Result<Self> {
        Ok(Self())
    }
}

/// Takes the listening socket from the process serving on `path`. Blocking: run it before the
/// runtime serves, or on a blocking thread.
///
/// # Errors
///
/// [`HandoverError::NoProcess`] when no process serves on `path` (always, off Unix), and
/// another [`HandoverError`] when the old process can't be reached or sends nothing.
pub fn take(path: &Path) -> Result<TcpListener, HandoverError> {
    #[cfg(unix)]
    return unix::take(path);
    #[cfg(not(unix))]
    {
        let _ = path;
        Err(HandoverError::NoProcess)
    }
}

/// The old process's side: listens on `path`, and gives `listener` to the first process that
/// asks. Resolves once it has (the caller then stops accepting and drains); an error leaves
/// the old process serving.
///
/// # Errors
///
/// [`HandoverError`] when the handover socket can't be made, and
/// [`HandoverError::Unsupported`] off Unix.
#[cfg_attr(
    not(unix),
    expect(
        clippy::unused_async,
        reason = "the same signature as on Unix, where it awaits"
    )
)]
pub async fn give(path: PathBuf, listener: Handoff) -> Result<(), HandoverError> {
    #[cfg(unix)]
    return unix::give(path, listener).await;
    #[cfg(not(unix))]
    {
        let _ = (path, listener);
        Err(HandoverError::Unsupported)
    }
}

/// The handover over a Unix socket.
#[cfg(unix)]
mod unix {
    use std::io::{IoSlice, IoSliceMut, Read as _, Write as _};
    use std::mem::MaybeUninit;
    use std::net::TcpListener;
    use std::os::fd::{AsFd as _, OwnedFd};
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    use rustix::net::{
        RecvAncillaryBuffer, RecvAncillaryMessage, RecvFlags, SendAncillaryBuffer,
        SendAncillaryMessage, SendFlags,
    };

    use super::{Handoff, HandoverError};

    /// What the new process asks.
    const ASK: &[u8; 4] = b"take";
    /// What the old one answers beside the socket.
    const GIVE: &[u8; 4] = b"give";
    /// How long the new process waits for the old one.
    const WAIT: Duration = Duration::from_secs(10);

    fn socket_error(path: &Path) -> impl FnOnce(std::io::Error) -> HandoverError + '_ {
        move |source| HandoverError::Socket {
            path: path.to_owned(),
            source,
        }
    }

    /// Takes the listening socket from the process serving on `path`. Blocking: run it before the
    /// runtime serves, or on a blocking thread.
    ///
    /// # Errors
    ///
    /// [`HandoverError::NoProcess`] when no process serves on `path`, and another
    /// [`HandoverError`] when the old process can't be reached or sends nothing.
    pub(super) fn take(path: &Path) -> Result<TcpListener, HandoverError> {
        let mut stream = match UnixStream::connect(path) {
            Ok(stream) => stream,
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                ) =>
            {
                return Err(HandoverError::NoProcess);
            }
            Err(error) => return Err(socket_error(path)(error)),
        };
        stream
            .set_read_timeout(Some(WAIT))
            .map_err(socket_error(path))?;
        stream.write_all(ASK).map_err(socket_error(path))?;
        let mut answer = [0; GIVE.len()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = RecvAncillaryBuffer::new(&mut space);
        let mut iov = [IoSliceMut::new(&mut answer)];
        // Linux sets close-on-exec as the socket arrives; elsewhere it is set just after.
        #[cfg(target_os = "linux")]
        let flags = RecvFlags::CMSG_CLOEXEC;
        #[cfg(not(target_os = "linux"))]
        let flags = RecvFlags::empty();
        rustix::net::recvmsg(stream.as_fd(), &mut iov, &mut control, flags)
            .map_err(|error| socket_error(path)(error.into()))?;
        let mut received: Option<OwnedFd> = None;
        for message in control.drain() {
            if let RecvAncillaryMessage::ScmRights(fds) = message {
                for fd in fds {
                    received.get_or_insert(fd);
                }
            }
        }
        let fd = received.ok_or(HandoverError::NoSocket)?;
        #[cfg(not(target_os = "linux"))]
        rustix::io::fcntl_setfd(&fd, rustix::io::FdFlags::CLOEXEC)
            .map_err(|error| socket_error(path)(error.into()))?;
        if answer != *GIVE {
            return Err(HandoverError::NoSocket);
        }
        Ok(TcpListener::from(fd))
    }

    /// The old process's side: listens on `path`, and gives `listener` to the first process that
    /// asks. Resolves once it has (the caller then stops accepting and drains); an error leaves
    /// the old process serving.
    ///
    /// # Errors
    ///
    /// [`HandoverError`] when the handover socket can't be made.
    pub(super) async fn give(path: PathBuf, listener: Handoff) -> Result<(), HandoverError> {
        let listener = listener.0;
        // A socket file left by a process that died is in the way.
        drop(std::fs::remove_file(&path));
        let socket = UnixListener::bind(&path).map_err(socket_error(&path))?;
        socket.set_nonblocking(true).map_err(socket_error(&path))?;
        let socket = tokio::net::UnixListener::from_std(socket).map_err(socket_error(&path))?;
        loop {
            let (stream, _) = socket.accept().await.map_err(socket_error(&path))?;
            let Ok(stream) = stream.into_std() else {
                continue;
            };
            let listener = listener.try_clone().map_err(socket_error(&path))?;
            let given = tokio::task::spawn_blocking(move || hand(stream, &listener)).await;
            match given {
                Ok(Ok(())) => {
                    drop(std::fs::remove_file(&path));
                    tracing::info!("handed the listening socket to the new process");
                    return Ok(());
                }
                Ok(Err(error)) => tracing::warn!(%error, "a handover failed; still serving"),
                Err(error) => tracing::warn!(%error, "a handover failed; still serving"),
            }
        }
    }

    fn hand(mut stream: UnixStream, listener: &OwnedFd) -> std::io::Result<()> {
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(WAIT))?;
        let mut ask = [0; ASK.len()];
        stream.read_exact(&mut ask)?;
        if ask != *ASK {
            return Err(std::io::Error::other("not a handover request"));
        }
        let fds = [listener.as_fd()];
        let mut space = [MaybeUninit::uninit(); rustix::cmsg_space!(ScmRights(1))];
        let mut control = SendAncillaryBuffer::new(&mut space);
        if !control.push(SendAncillaryMessage::ScmRights(&fds)) {
            return Err(std::io::Error::other("no room for the socket"));
        }
        rustix::net::sendmsg(
            stream.as_fd(),
            &[IoSlice::new(GIVE)],
            &mut control,
            SendFlags::empty(),
        )?;
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::fd::OwnedFd;
    use std::time::Duration;

    use super::*;

    #[tokio::test]
    async fn a_listening_socket_passes_between_processes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("handover.sock");
        let old = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = old.local_addr().unwrap();
        let giving = tokio::spawn(give(path.clone(), Handoff(OwnedFd::from(old))));
        let taken = tokio::task::spawn_blocking(move || {
            for _ in 0..50 {
                if let Ok(listener) = take(&path) {
                    return listener;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            panic!("no handover");
        })
        .await
        .unwrap();
        giving.await.unwrap().unwrap();
        assert_eq!(taken.local_addr().unwrap(), address);
        // A connection queued on the old socket is accepted by the new one.
        let client = std::net::TcpStream::connect(address).unwrap();
        let (accepted, _) = taken.accept().unwrap();
        assert_eq!(accepted.peer_addr().unwrap(), client.local_addr().unwrap());
    }
}
