//! Pairing through the relay (`docs/sealed.md`, "Pairing in a sealed session"): CPace in a
//! pairing session, so the code itself is never sent; or, for a computer of the machine's own
//! account, the account join, with no code at all.

use std::borrow::Cow;
use std::io::Read;
use std::time::Duration;

use http::header::{ACCEPT, CONTENT_TYPE};
use http::uri::PathAndQuery;
use http::{HeaderValue, Method, StatusCode};
use opensecond_api::auth::{AuthRefusal, AuthReply};
use opensecond_api::error::ErrorBody;
use opensecond_api::ids::InstallId;
use opensecond_api::sealed::{
    AccountJoin, AccountJoinAnswer, PAIR_ACCOUNT, PAIR_FINISH, PAIR_START, PairFinish, PairStart,
    PairStartAnswer,
};
use opensecond_identity::Base64Bytes;
use opensecond_sealed::pairing::DevicePairing;

use super::super::{Body, Request, Timeouts, Transport, TransportError};
use super::io::Command;
use super::{AcceptKind, Dial, Sealed};

/// The longest answer to `start` or `finish` read.
const MAX_ANSWER: u64 = 64 * 1024;

/// What the device says about itself when it pairs, as `POST /api/auth/pair` reads it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PairingDevice {
    /// This installation: the same install pairing again keeps its device row.
    pub install: Option<InstallId>,
    /// The device's name in the device list.
    pub name: String,
    /// The kind of device (`macOS`, `linux`, `Pixel 8`).
    pub model: String,
}

/// Why pairing through the relay failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PairError {
    /// No slot's tag verified: the code is wrong (or used, or expired). The session is closed,
    /// and nothing more was sent.
    #[error("That code isn't right. Check it, or make a new one.")]
    WrongCode,
    /// The machine refused, in its own words (a code used meanwhile, too many wrong codes).
    #[error("{0}")]
    Refused(AuthRefusal),
    /// The answer named another machine, or another key, than the session's.
    #[error("the pairing answer came from another machine")]
    WrongMachine,
    /// The session isn't a pairing session that has opened.
    #[error("the sealed session isn't a pairing session")]
    NotPairing,
    /// No randomness for the exchange.
    #[error("no randomness for pairing")]
    Random,
    /// The machine's answer wasn't the contract's JSON.
    #[error("couldn't read the machine's answer")]
    Decode(#[source] serde_json::Error),
    /// The session or a request failed.
    #[error(transparent)]
    Transport(#[from] TransportError),
}

impl<D: Dial> Sealed<D> {
    /// Pairs this device with the machine through this pairing session, with the code typed
    /// as `code`: `start` with four CPace shares bound to the session's handshake hash, then
    /// `finish` with the slot whose tag verified. On a 200 the answer's machine must be the
    /// session's (its id and the key message 2 proved); the session becomes the new row's
    /// device session, its ticket is kept, and the grant is returned for the caller to keep
    /// with the key it pins ([`Sealed::machine_key`]).
    ///
    /// # Errors
    ///
    /// [`PairError::WrongCode`] when no slot's tag verifies (the session is then closed);
    /// [`PairError::Refused`] when the machine refuses `start` or `finish`;
    /// [`PairError::WrongMachine`]; [`PairError::NotPairing`] for a session that isn't a
    /// pairing session; the transport's errors.
    pub fn pair(
        &self,
        code: &str,
        device: &PairingDevice,
        timeouts: Timeouts,
    ) -> Result<AuthReply, PairError> {
        let opening = timeouts.connect().unwrap_or(Duration::from_secs(10));
        if self.wait_open(opening)? != AcceptKind::Pairing {
            return Err(PairError::NotPairing);
        }
        let (hash, key) = {
            let view = self.shared().lock();
            (view.handshake_hash, view.machine_key)
        };
        let (Some(hash), Some(key)) = (hash, key) else {
            return Err(PairError::NotPairing);
        };
        let machine = self.route().machine;
        let (pairing, shares) =
            DevicePairing::start(&machine, hash, code).map_err(|_| PairError::Random)?;
        let start = PairStart {
            shares: shares.map(Base64Bytes::new),
        };
        let (status, bytes) = self.post(PAIR_START, &start, timeouts)?;
        if status != StatusCode::OK {
            return Err(PairError::Refused(refusal(status, &bytes)));
        }
        let answer: PairStartAnswer = serde_json::from_slice(&bytes).map_err(PairError::Decode)?;
        let found = pairing.finish(
            &answer.shares.map(Base64Bytes::into_bytes),
            &answer.confirms.map(Base64Bytes::into_bytes),
        );
        let Ok((slot, confirm)) = found else {
            self.close();
            return Err(PairError::WrongCode);
        };
        let finish = PairFinish {
            slot,
            confirm: Base64Bytes::new(confirm),
            install: device.install.clone(),
            name: device.name.clone(),
            model: device.model.clone(),
            platform: None,
        };
        let (status, bytes) = self.post(PAIR_FINISH, &finish, timeouts)?;
        let reply: AuthReply = match serde_json::from_slice(&bytes) {
            Ok(reply) => reply,
            Err(_) if status != StatusCode::OK => {
                return Err(PairError::Refused(refusal(status, &bytes)));
            }
            Err(error) => return Err(PairError::Decode(error)),
        };
        if status != StatusCode::OK || !reply.ok {
            return Err(PairError::Refused(AuthRefusal {
                status: status.as_u16(),
                error: reply.error.unwrap_or_else(|| refusal(status, &bytes).error),
            }));
        }
        let same = reply
            .machine
            .is_some_and(|identity| *identity.id() == machine && *identity.public_key() == key);
        if !same {
            self.close();
            return Err(PairError::WrongMachine);
        }
        if let Some(ticket) = reply.ticket {
            self.tickets().save(&machine, &self.route().host, ticket);
        }
        self.shared().command(Command::Paired);
        Ok(reply)
    }

    /// Pairs with the machine on its own account through this pairing session, with no code:
    /// the machine asks the account directory whether `join`'s account token makes it a Home
    /// (enough for a client, with no `runner`) and, when `join` brings a runner, this device
    /// (the id of the session's identity key) a Device that joined it. On
    /// a 200 the answer's machine must be the session's; the session becomes the new row's
    /// device session and its ticket is kept, and the grant (with the runner's token when
    /// `join` asked for one) is returned for the caller to keep.
    ///
    /// # Errors
    ///
    /// [`PairError::Refused`] when the machine refuses (its sentence says why: sign in again,
    /// another account's Home, a runner's computer not linked as its Device yet, or the
    /// directory can't be asked);
    /// [`PairError::WrongMachine`]; [`PairError::NotPairing`]; the transport's errors.
    pub fn join_account(
        &self,
        join: &AccountJoin,
        timeouts: Timeouts,
    ) -> Result<AccountJoinAnswer, PairError> {
        let opening = timeouts.connect().unwrap_or(Duration::from_secs(10));
        if self.wait_open(opening)? != AcceptKind::Pairing {
            return Err(PairError::NotPairing);
        }
        let Some(key) = self.shared().lock().machine_key else {
            return Err(PairError::NotPairing);
        };
        let machine = self.route().machine;
        let (status, bytes) = self.post(PAIR_ACCOUNT, join, timeouts)?;
        if status != StatusCode::OK {
            let refusal = serde_json::from_slice::<AuthReply>(&bytes)
                .ok()
                .and_then(|reply| reply.error)
                .map_or_else(
                    || refusal(status, &bytes),
                    |error| AuthRefusal {
                        status: status.as_u16(),
                        error,
                    },
                );
            return Err(PairError::Refused(refusal));
        }
        let answer: AccountJoinAnswer =
            serde_json::from_slice(&bytes).map_err(PairError::Decode)?;
        let same = answer
            .device
            .machine
            .is_some_and(|identity| *identity.id() == machine && *identity.public_key() == key);
        if !same {
            self.close();
            return Err(PairError::WrongMachine);
        }
        if let Some(ticket) = answer.device.ticket {
            self.tickets().save(&machine, &self.route().host, ticket);
        }
        self.shared().command(Command::Paired);
        Ok(answer)
    }

    /// `POST`s `body` as JSON to `path` in the session: the answer's status and body.
    fn post<T: serde::Serialize>(
        &self,
        path: &'static str,
        body: &T,
        timeouts: Timeouts,
    ) -> Result<(StatusCode, Vec<u8>), PairError> {
        let json = serde_json::to_vec(body).map_err(PairError::Decode)?;
        let request = Request::new(Method::POST, PathAndQuery::from_static(path))
            .with_header(CONTENT_TYPE, HeaderValue::from_static("application/json"))
            .with_header(ACCEPT, HeaderValue::from_static("application/json"))
            .with_body(Body::Bytes(Cow::Owned(json)));
        let answer = self.send(request, timeouts)?;
        let status = answer.status();
        let mut bytes = Vec::new();
        answer
            .into_body()
            .take(MAX_ANSWER)
            .read_to_end(&mut bytes)
            .map_err(TransportError::from)?;
        Ok((status, bytes))
    }
}

/// A refusal's words: its `error`, or a sentence for the status.
fn refusal(status: StatusCode, bytes: &[u8]) -> AuthRefusal {
    let error = serde_json::from_slice::<ErrorBody>(bytes).map_or_else(
        |_| "Pairing failed. Try again.".to_owned(),
        |body| body.error,
    );
    AuthRefusal {
        status: status.as_u16(),
        error,
    }
}
