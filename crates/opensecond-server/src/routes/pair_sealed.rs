//! Pairing through the relay, in a pairing session: `POST /api/auth/pair/sealed/start` and
//! `POST /api/auth/pair/sealed/finish` (`docs/sealed.md`, "Pairing in a sealed session"). The
//! code is never sent: four CPace slots, bound to the session's handshake hash, prove it. And
//! `POST /api/auth/pair/sealed/account`, where a computer of the machine's own account joins it
//! as a Device with no code, the account directory vouching for it.

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use opensecond_api::auth::AuthReply;
use opensecond_api::ids::InstallId;
use opensecond_api::runner::pairing::PairedRunner;
use opensecond_api::sealed::{
    AccountJoin, AccountJoinAnswer, PairFinish, PairStart, PairStartAnswer, SLOTS,
};
use opensecond_core::DeviceDetails;
use opensecond_core::pairing::PairingRefusal;
use opensecond_identity::{Base64Bytes, CodeHash, UnixMillis};
use opensecond_sealed::CloseCode;
use opensecond_sealed::pairing::MachinePairing;

use crate::app::AppState;
use crate::error::{ApiError, refusal_message};
use crate::extract::{Invalid, JsonBody, Valid};
use crate::identity::Machine;
use crate::sealed::{Pairing, SealedPeer};
use crate::services::account_directory::JoinRefusal;
use crate::services::pairing::PairingError;

/// The sentence for a start or finish that broke the exchange's rules.
const FAILED: &str = "Pairing failed. Try again.";

fn join_refusal_response(refusal: &JoinRefusal) -> (StatusCode, &'static str) {
    match refusal {
        JoinRefusal::SignIn => (
            StatusCode::UNAUTHORIZED,
            "Your account sign-in has expired. Sign in again, then connect.",
        ),
        JoinRefusal::NotThisAccount => (
            StatusCode::FORBIDDEN,
            "This Home belongs to another account.",
        ),
        JoinRefusal::NotJoined => (
            StatusCode::FORBIDDEN,
            "Link this computer to your account as a Device of this Home, then join.",
        ),
        _ => (
            StatusCode::SERVICE_UNAVAILABLE,
            "Your account can't be checked right now. Try again in a minute.",
        ),
    }
}

fn refused(status: StatusCode, error: &str) -> Response {
    (status, Json(AuthReply::refused(status.as_u16(), error))).into_response()
}

/// Ends the pairing session's attempt with `pairing-over`, and answers `response`.
fn over(peer: &SealedPeer, response: Response) -> Response {
    *peer.pairing() = Pairing::Over;
    peer.close(CloseCode::PairingOver);
    response
}

/// The device's four CPace shares; the machine answers its own four and a confirmation tag
/// per slot. Only in a pairing session, once, within 10 s of its `accept`; the attempt counts
/// on the wrong-code brake from here.
#[utoipa::path(
    post,
    path = "/api/auth/pair/sealed/start",
    tag = "auth",
    request_body = PairStart,
    responses(
        (status = 200, description = "The machine's shares and tags", body = PairStartAnswer),
        (status = 400, description = "A share that doesn't decode, or a second start", body = AuthReply),
        (status = 401, description = "Not in a pairing session", body = AuthReply),
        (
            status = 429,
            description = "Too many wrong codes lately, for every caller",
            body = AuthReply,
            headers(("retry-after" = u64, description = "Seconds until a code is taken again"))
        ),
    )
)]
pub(super) async fn start(
    State(app): State<AppState>,
    peer: Option<Extension<SealedPeer>>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let Some(Extension(peer)) = peer.filter(|Extension(peer)| peer.row().is_none()) else {
        return ApiError::SignInRequired.into_response();
    };
    if !matches!(*peer.pairing(), Pairing::Waiting) {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    }
    let Ok(JsonBody(body)) = body else {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    };
    let Ok(start) = serde_json::from_value::<PairStart>(body) else {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    };
    let (attempt, codes) = match app.pairing().sealed_start().await {
        Ok(started) => started,
        Err(error) => return over(&peer, ApiError::from(error).into_response()),
    };
    let Some(machine) = app.machine() else {
        return over(&peer, ApiError::Internal.into_response());
    };
    let shares = start.shares.map(Base64Bytes::into_bytes);
    let hashes: Vec<CodeHash> = codes
        .iter()
        .map(|(_, hash)| CodeHash::from_bytes(*hash.as_bytes()))
        .collect();
    match MachinePairing::answer(&machine.id(), peer.handshake_hash(), &shares, &hashes) {
        Ok((exchange, answer)) => {
            *peer.pairing() = Pairing::Started {
                exchange: Box::new(exchange),
                codes: codes.into_iter().map(|(id, _)| id).collect(),
                attempt,
            };
            Json(PairStartAnswer {
                ok: true,
                status: 200,
                shares: answer.shares.map(Base64Bytes::new),
                confirms: answer.confirms.map(Base64Bytes::new),
            })
            .into_response()
        }
        // The attempt stays counted.
        Err(_) => over(&peer, refused(StatusCode::BAD_REQUEST, FAILED)),
    }
}

/// The device's slot and its confirmation tag, with its install, name and model: the code is
/// used up and the device's row made, with the session's identity key on it, and the session
/// becomes the new row's device session. The answer is pairing's, with `machine` and the
/// first relay `ticket`.
#[utoipa::path(
    post,
    path = "/api/auth/pair/sealed/finish",
    tag = "auth",
    request_body = PairFinish,
    responses(
        (status = 200, description = "Paired: the device's session and its relay ticket", body = AuthReply),
        (status = 400, description = "No start in this session, or a slot that isn't 0 to 3", body = AuthReply),
        (status = 401, description = "The tag doesn't verify, or the code was used or expired meanwhile", body = AuthReply),
    )
)]
pub(super) async fn finish(
    State(app): State<AppState>,
    peer: Option<Extension<SealedPeer>>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let Some(Extension(peer)) = peer.filter(|Extension(peer)| peer.row().is_none()) else {
        return ApiError::SignInRequired.into_response();
    };
    let Ok(JsonBody(body)) = body else {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    };
    let Ok(Valid(request)) = Valid::<PairFinish>::check(body) else {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    };
    let started = std::mem::replace(&mut *peer.pairing(), Pairing::Over);
    let Pairing::Started {
        exchange,
        codes,
        attempt,
    } = started
    else {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    };
    let slot = usize::from(request.slot);
    if slot >= SLOTS {
        return over(&peer, refused(StatusCode::BAD_REQUEST, FAILED));
    }
    let wrong = refusal_message(PairingRefusal::Unknown);
    let (Some(code), true) = (
        codes.get(slot),
        exchange.check(request.slot, request.confirm.as_bytes()),
    ) else {
        return over(&peer, refused(StatusCode::UNAUTHORIZED, &wrong));
    };
    let device = DeviceDetails::new(
        Some(&request.name),
        Some(&request.model),
        request.install.as_ref().map(InstallId::as_str),
    )
    .with_platform(request.platform.as_deref());
    let key = peer.key();
    let (session, change) = match app
        .pairing()
        .sealed_redeem(attempt, *code, &device, key.as_bytes())
        .await
    {
        Ok(paired) => paired,
        Err(PairingError::Refused(refusal)) => {
            return over(
                &peer,
                refused(StatusCode::UNAUTHORIZED, &refusal_message(refusal)),
            );
        }
        Err(error) => return over(&peer, ApiError::from(error).into_response()),
    };
    app.sealed().displaced(change);
    let now = UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX);
    let ticket = app
        .sealed()
        .issue_ticket_for(session.device, now, peer.relay_domain())
        .await
        .ok();
    peer.paired(session.device);
    app.notify_onboarding_changed().await;
    Json(AuthReply {
        machine: app.machine().map(Machine::identity),
        ticket,
        ..super::auth::accepted(&session)
    })
    .into_response()
}

/// A device of the machine's own account pairs with no code: the account directory lists the
/// token's machines, and the join is taken when the machine is a Home there. A client (no
/// `runner`: a phone, or a desktop app's chats) needs nothing more, and is never listed in the
/// directory itself. A computer that joins with its runner also needs the session's device (its
/// identity key's id) listed as a Device that joined this Home, and its runner is paired in the
/// same step. The device's row is made with the session's identity key on it, and the session
/// becomes the new row's device session. Only in a pairing session, once, on a machine reached
/// through a relay with a directory. The token goes no further.
#[utoipa::path(
    post,
    path = "/api/auth/pair/sealed/account",
    tag = "auth",
    request_body = AccountJoin,
    responses(
        (status = 200, description = "Paired: the device's session and relay ticket, and its runner's token when it joined with one", body = AccountJoinAnswer),
        (status = 400, description = "Not a join this machine can read, or a second try in the session", body = AuthReply),
        (status = 401, description = "Not in a pairing session, or the directory refused the token: sign in to the account again", body = AuthReply),
        (status = 403, description = "This machine isn't a Home of the account, or a joining runner's computer isn't linked as one of its Devices", body = AuthReply),
        (status = 404, description = "This machine isn't reached through a relay with an account directory", body = AuthReply),
        (status = 503, description = "The account directory can't be asked now, or the runner couldn't be paired", body = AuthReply),
    )
)]
pub(super) async fn account(
    State(app): State<AppState>,
    peer: Option<Extension<SealedPeer>>,
    body: Result<JsonBody, Invalid>,
) -> Response {
    let Some(Extension(peer)) = peer.filter(|Extension(peer)| peer.row().is_none()) else {
        return ApiError::SignInRequired.into_response();
    };
    // One try per session, and none after a CPace start. A refusal leaves the session open
    // for its answer to arrive; the device closes it, or its pairing deadline does.
    if !matches!(
        std::mem::replace(&mut *peer.pairing(), Pairing::Over),
        Pairing::Waiting
    ) {
        return refused(StatusCode::BAD_REQUEST, FAILED);
    }
    let Ok(JsonBody(body)) = body else {
        return refused(StatusCode::BAD_REQUEST, FAILED);
    };
    let Ok(Valid(join)) = Valid::<AccountJoin>::check(body) else {
        return refused(StatusCode::BAD_REQUEST, FAILED);
    };
    let (Some(machine), Some(directory)) = (app.machine(), app.sealed().account_directory()) else {
        return refused(
            StatusCode::NOT_FOUND,
            "This computer isn't linked to an account, so it can't be joined that way.",
        );
    };
    // A client is taken on the Home's place in the account alone; a computer that brings its
    // runner must be linked as a Device of this Home too.
    let device_id = join.runner.as_ref().map(|_| peer.key().machine_id());
    if let Err(refusal) = directory
        .check_join(&join.account_token, &machine.id(), device_id.as_ref())
        .await
    {
        tracing::info!(%refusal, runner = join.runner.is_some(), "refused an account pairing");
        let (status, sentence) = join_refusal_response(&refusal);
        return refused(status, sentence);
    }
    // The runner first: if its name can't be had, nothing is paired.
    let runner = match &join.runner {
        Some(runner) => match app.runner_pairing().pair_joined(runner).await {
            Ok(paired) => Some(paired),
            Err(error) => {
                tracing::warn!(%error, "a joining computer's runner wasn't paired");
                return refused(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "This computer couldn't be added for its work. Try again in a minute.",
                );
            }
        },
        None => None,
    };
    let device = DeviceDetails::new(
        Some(&join.name),
        Some(&join.model),
        join.install.as_ref().map(InstallId::as_str),
    )
    .with_platform(join.platform.as_deref());
    let (session, change) = match app
        .pairing()
        .account_redeem(&device, peer.key().as_bytes())
        .await
    {
        Ok(paired) => paired,
        Err(error) => {
            if let Some(runner) = &runner
                && let Err(error) = app.runner_pairing().forget(&runner.pairing.name).await
            {
                tracing::error!(%error, "a joining computer's runner wasn't taken back");
            }
            return ApiError::from(error).into_response();
        }
    };
    app.sealed().displaced(change);
    let now = UnixMillis::try_from(std::time::SystemTime::now()).unwrap_or(UnixMillis::MAX);
    let ticket = app
        .sealed()
        .issue_ticket_for(session.device, now, peer.relay_domain())
        .await
        .ok();
    peer.paired(session.device);
    app.notify_onboarding_changed().await;
    tracing::info!(device = %session.device, runner = runner.is_some(), "a device of the account paired");
    Json(AccountJoinAnswer {
        device: AuthReply {
            machine: app.machine().map(Machine::identity),
            ticket,
            ..super::auth::accepted(&session)
        },
        runner: runner.map(|paired| PairedRunner {
            name: paired.pairing.name,
            token: paired.pairing.token,
        }),
    })
    .into_response()
}
