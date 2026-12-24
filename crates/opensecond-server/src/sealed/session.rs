//! One stream's sealed session, from the device's preamble to its end (`docs/sealed.md`,
//! "The state machine", machine side).

use std::collections::HashMap;
use std::future::poll_fn;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use opensecond_api::relay::MarkKind;
use opensecond_core::DeviceId;
use opensecond_identity::{Host, PublicKey, RelayDomain, UnixMillis};
use opensecond_sealed::{
    AcceptKind, CloseCode, Decision, Machine, MachineConfig, MachineError, MachineEvent, Ticket,
};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc;
use tokio::time::{Instant, sleep_until};
use tokio_util::compat::{FuturesAsyncReadCompatExt, TokioAsyncReadCompatExt};
use tokio_util::sync::CancellationToken;

use super::early_data::{self, EarlyDataMeta};
use super::listener::InnerStream;
use super::peer::{Pairing, SealedPeer};
use super::registry::{Control, SessionId};
use crate::app::AppState;
use crate::uplink::UplinkHandle;

/// The session's deadlines (`docs/sealed.md`, "Timers"), the spec's by default; tests shorten
/// them.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Timings {
    /// From the stream's opening to message 1.
    pub(crate) message1: Duration,
    /// From the stream's opening to message 3.
    pub(crate) message3: Duration,
    /// From a pairing session's `accept` to its `start`.
    pub(crate) pairing_start: Duration,
    /// From a pairing session's `accept` to its end, unless it pairs.
    pub(crate) pairing: Duration,
    /// From a device session's `accept` (or its pairing) to its end.
    pub(crate) lifetime: Duration,
    /// How often an open session checks its timers and rekeys.
    pub(crate) tick: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            message1: Duration::from_secs(5),
            message3: Duration::from_secs(10),
            pairing_start: Duration::from_secs(10),
            pairing: Duration::from_secs(120),
            lifetime: Duration::from_hours(24),
            tick: Duration::from_secs(30),
        }
    }
}

/// The most inner streams open at once in one session.
const INNER_STREAMS: usize = 64;
/// Each inner stream's window, fixed.
const INNER_WINDOW: usize = 256 * 1024;

/// The server's clock, as statements and the anti-replay cache read it.
fn clock_now(app: &AppState) -> UnixMillis {
    let millis = u64::try_from(app.clock().now().as_millisecond()).unwrap_or(0);
    UnixMillis::new(millis).unwrap_or(UnixMillis::MAX)
}

/// The uplink metadata identifying where an accepted sealed stream arrived.
pub(crate) struct StreamOrigin {
    pub(crate) stream: u32,
    pub(crate) uplink: UplinkHandle,
    pub(crate) relay_domain: RelayDomain,
    pub(crate) relay_host: Host,
}

/// Serves the sealed session on one stream the uplink accepted. Inner streams go to `inner`.
#[expect(clippy::too_many_lines, reason = "one session's whole life, in order")]
pub(crate) async fn serve_stream<S>(
    mut raw: S,
    origin: StreamOrigin,
    app: AppState,
    inner: mpsc::Sender<InnerStream>,
    timings: Timings,
    stop: CancellationToken,
) where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let StreamOrigin {
        stream,
        uplink,
        relay_domain,
        relay_host,
    } = origin;
    let sealed = app.sealed().clone();
    let (Some(static_key), Some(machine_id)) = (
        sealed.static_key(clock_now(&app)),
        app.machine().map(crate::identity::Machine::id),
    ) else {
        return;
    };
    let mut machine = Machine::with_replay_cache(
        MachineConfig {
            static_key,
            machine: machine_id,
            relay_host: relay_host.clone(),
            speaks: opensecond_sealed::preamble::SPEAKS.to_vec(),
        },
        sealed.replay_cache(),
    );
    let opened = Instant::now();
    let mut buffer = vec![0_u8; 16 * 1024];

    // The handshake, to message 3 (or Noise_IK flight 1) and the decision.
    let (device, handshake_hash) = loop {
        let deadline = if machine.has_message1() {
            opened + timings.message3
        } else {
            opened + timings.message1
        };
        let read = tokio::select! {
            read = raw.read(&mut buffer) => read,
            () = sleep_until(deadline) => return,
            () = stop.cancelled() => return,
        };
        let Ok(read @ 1..) = read else {
            return;
        };
        let received = machine.receive(&buffer[..read], clock_now(&app));
        let output = machine.take_output();
        let event = machine.poll_event();
        if let Some(MachineEvent::Declined) = event {
            uplink.mark(stream, MarkKind::Declined).await;
            finish(&mut raw, &output).await;
            return;
        }
        match received {
            Ok(()) => {}
            // Nothing to trust (or replayed/expired empty Noise_IK flight 1): reset stream.
            Err(MachineError::Cut | MachineError::Replay(_)) => return,
            Err(_) => {
                finish(&mut raw, &output).await;
                return;
            }
        }
        if !output.is_empty() && raw.write_all(&output).await.is_err() {
            return;
        }
        if let Some(MachineEvent::Hello {
            device,
            handshake_hash,
        }) = event
        {
            break (device, handshake_hash);
        }
    };

    let replay_rejected = machine.early_data_replay_rejected().is_some();
    let (control, mut controls) = mpsc::unbounded_channel();
    let Some(admitted) = decide(
        &app,
        device,
        &relay_domain,
        clock_now(&app),
        control.clone(),
        replay_rejected,
    )
    .await
    else {
        return;
    };
    let mut session = admitted.session;
    let mut pending_admit = admitted.pending_admit;
    let row = admitted.row;
    if let Some(mark) = admitted.mark {
        uplink.mark(stream, mark).await;
    }
    if machine.decide(admitted.decision).is_err() {
        release(&app, session);
        return;
    }
    let output = machine.take_output();
    let Some(kind) = machine.open_kind() else {
        finish(&mut raw, &output).await;
        release(&app, session);
        return;
    };
    if raw.write_all(&output).await.is_err() {
        release(&app, session);
        return;
    }
    let peer = SealedPeer::new(
        device,
        handshake_hash,
        Some((relay_domain, relay_host)),
        row,
        control.clone(),
    );

    // The inner yamux, over a byte pipe the session fills and drains.
    let (inner_side, pump) = tokio::io::duplex(INNER_WINDOW);
    let mut config = yamux::Config::default();
    config.set_max_num_streams(INNER_STREAMS);
    config.set_max_connection_receive_window(Some(INNER_STREAMS * INNER_WINDOW));
    let mut connection = yamux::Connection::new(inner_side.compat(), config, yamux::Mode::Server);
    let early_streams: Arc<Mutex<HashMap<u32, EarlyDataMeta>>> =
        Arc::new(Mutex::new(HashMap::new()));
    let accepting_early = Arc::clone(&early_streams);
    let serving_peer = peer.clone();
    let accepting = tokio::spawn(async move {
        while let Some(Ok(stream)) = poll_fn(|cx| connection.poll_next_inbound(cx)).await {
            let stream_id = stream.id().val();
            let meta = accepting_early
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&stream_id)
                .copied();
            let stream_peer = match meta {
                Some(meta) => serving_peer.with_early_data(meta),
                None => serving_peer.clone(),
            };
            if inner.send((stream.compat(), stream_peer)).await.is_err() {
                break;
            }
        }
    });
    let (mut pump_read, mut pump_write) = tokio::io::split(pump);
    let mut drained = vec![0_u8; 16 * 1024];
    let mut invalid_early = false;
    for event in std::iter::from_fn(|| machine.poll_event()) {
        match event {
            MachineEvent::EarlyData0Rtt { data, rejected } => {
                let Ok(stream_ids) = early_data::extract_yamux_stream_ids(&data) else {
                    invalid_early = true;
                    break;
                };
                {
                    let mut map = early_streams.lock().unwrap_or_else(PoisonError::into_inner);
                    let meta = EarlyDataMeta {
                        replay_rejected: rejected,
                    };
                    for id in stream_ids {
                        map.insert(id, meta);
                    }
                }
                if pump_write.write_all(&data).await.is_err() {
                    break;
                }
            }
            MachineEvent::Data(bytes) if pump_write.write_all(&bytes).await.is_err() => {
                break;
            }
            _ => {}
        }
    }
    if invalid_early {
        machine.close(CloseCode::Protocol, "");
        finish(&mut raw, &machine.take_output()).await;
        accepting.abort();
        release(&app, session);
        return;
    }

    let accepted_at = Instant::now();
    let unverified_until = accepted_at + timings.message1;
    let mut pairing_until = (kind == AcceptKind::Pairing).then(|| accepted_at + timings.pairing);
    let mut start_by = (kind == AcceptKind::Pairing).then(|| accepted_at + timings.pairing_start);
    let mut lifetime = (kind == AcceptKind::Device).then(|| {
        if pending_admit.is_some() {
            unverified_until
        } else {
            accepted_at + timings.lifetime
        }
    });
    let mut ticker = tokio::time::interval(timings.tick);
    ticker.tick().await;
    let closing: Option<CloseCode> = loop {
        tokio::select! {
            biased;
            control = controls.recv() => match control {
                Some(Control::Close(code)) => break Some(code),
                Some(Control::Paired(row)) => {
                    machine.paired();
                    sealed_promote(&app, session, row);
                    uplink.mark(stream, MarkKind::Device).await;
                    pairing_until = None;
                    start_by = None;
                    lifetime = Some(Instant::now() + timings.lifetime);
                }
                None => break Some(CloseCode::Normal),
            },
            () = sleep_until(unverified_until), if pending_admit.is_some() => {
                break Some(CloseCode::Lifetime);
            }
            read = raw.read(&mut buffer) => {
                let Ok(read @ 1..) = read else {
                    // The device's side ended without a close: the session was cut.
                    break None;
                };
                let received = machine.receive(&buffer[..read], clock_now(&app));
                let output = machine.take_output();
                if let Err(error) = received {
                    if error != MachineError::Cut {
                        finish(&mut raw, &output).await;
                    }
                    break None;
                }
                let mut ended = false;
                let mut refuse_busy = false;
                for event in std::iter::from_fn(|| machine.poll_event()) {
                    match event {
                        MachineEvent::Data(bytes) => {
                            if let Some(pending_row) = pending_admit.take() {
                                let Some(admitted_session) = app
                                    .sealed()
                                    .registry()
                                    .admit_device(pending_row, control.clone())
                                else {
                                    uplink.mark(stream, MarkKind::Declined).await;
                                    refuse_busy = true;
                                    break;
                                };
                                session = Some(admitted_session);
                                uplink.mark(stream, MarkKind::Device).await;
                                lifetime = Some(Instant::now() + timings.lifetime);
                            }
                            if pump_write.write_all(&bytes).await.is_err() {
                                ended = true;
                            }
                        }
                        MachineEvent::Closed(_) => ended = true,
                        _ => {}
                    }
                }
                if !output.is_empty() && raw.write_all(&output).await.is_err() {
                    break None;
                }
                if refuse_busy {
                    break Some(CloseCode::Busy);
                }
                if ended || machine.is_closed() {
                    // The device closed: end our side too.
                    finish(&mut raw, &[]).await;
                    break None;
                }
            }
            read = pump_read.read(&mut drained) => {
                let Ok(read @ 1..) = read else {
                    break Some(CloseCode::Normal);
                };
                if machine.send(&drained[..read]).is_err() {
                    break Some(CloseCode::Lifetime);
                }
                let output = machine.take_output();
                if raw.write_all(&output).await.is_err() {
                    break None;
                }
            }
            _ = ticker.tick() => {
                let at = Instant::now();
                if start_by.is_some_and(|by| at >= by) && !started(&peer) {
                    break Some(CloseCode::PairingOver);
                }
                if pairing_until.is_some_and(|until| at >= until) {
                    break Some(CloseCode::PairingOver);
                }
                if lifetime.is_some_and(|until| at >= until) {
                    break Some(CloseCode::Lifetime);
                }
                if machine.tick(clock_now(&app)).is_err() {
                    break Some(CloseCode::Lifetime);
                }
                let output = machine.take_output();
                if !output.is_empty() && raw.write_all(&output).await.is_err() {
                    break None;
                }
            }
            () = stop.cancelled() => break Some(CloseCode::GoingAway),
        }
    };
    if let Some(code) = closing {
        machine.close(code, "");
        finish(&mut raw, &machine.take_output()).await;
    }
    accepting.abort();
    release(&app, session);
}

/// Writes `output`, then ends the stream's writing side (a yamux FIN).
async fn finish<S: AsyncWrite + Unpin>(raw: &mut S, output: &[u8]) {
    if raw.write_all(output).await.is_ok() {
        raw.shutdown().await.unwrap_or(());
    }
}

fn started(peer: &SealedPeer) -> bool {
    !matches!(*peer.pairing(), Pairing::Waiting)
}

fn release(app: &AppState, session: Option<SessionId>) {
    if let Some(session) = session {
        app.sealed().registry().remove(session);
    }
}

fn sealed_promote(app: &AppState, session: Option<SessionId>, row: DeviceId) {
    if let Some(session) = session {
        app.sealed().registry().promote(session, row);
    }
}

/// What the machine decided about a device whose hello passed.
struct Admitted {
    decision: Decision,
    mark: Option<MarkKind>,
    session: Option<SessionId>,
    row: Option<DeviceId>,
    /// Set when a paired device's `Noise_IK` flight 1 failed anti-replay: admission and relay
    /// marking wait until the first valid post-flight-2 transport record proves 1-RTT liveness.
    pending_admit: Option<DeviceId>,
}

/// The decision table of message 3 (`docs/sealed.md`): the key's active row with room for a
/// session gets `accept` (device) and a ticket; a key on no row gets a pairing session while a
/// code is outstanding and room remains, else `not-paired`; a limit reached gets `busy`.
///
/// When `replay_rejected` is `true`, no device slot is claimed and no ticket is issued (avoiding
/// DB writes, live-ticket retirement, and `PER_ROW` exhaustion from replayed flight-1 packets).
/// Unknown keys receive `not-paired` immediately without emitting `425` or entering pairing.
async fn decide(
    app: &AppState,
    device: PublicKey,
    relay_domain: &RelayDomain,
    at: UnixMillis,
    control: mpsc::UnboundedSender<Control>,
    replay_rejected: bool,
) -> Option<Admitted> {
    let sealed = app.sealed();
    let now = app.clock().now();
    let found = sealed.keys().find(device.as_bytes(), now).await;
    let row = match found {
        Ok(row) => row,
        Err(error) => {
            tracing::error!(%error, "a sealed session's device wasn't looked up");
            return None;
        }
    };
    if let Some(row) = row {
        if replay_rejected {
            return Some(Admitted {
                decision: Decision::Accept {
                    kind: AcceptKind::Device,
                    ticket: None,
                },
                mark: None,
                session: None,
                row: Some(row),
                pending_admit: Some(row),
            });
        }
        let Some(session) = sealed.registry().admit_device(row, control) else {
            return Some(busy());
        };
        let ticket = match sealed.issue_ticket_for(row, at, Some(relay_domain)).await {
            Ok(ticket) => Some(Ticket {
                id: ticket.id,
                expires: ticket.expires,
                signature: ticket.signature,
            }),
            Err(_) => None,
        };
        return Some(Admitted {
            decision: Decision::Accept {
                kind: AcceptKind::Device,
                ticket,
            },
            mark: Some(MarkKind::Device),
            session: Some(session),
            row: Some(row),
            pending_admit: None,
        });
    }
    if replay_rejected {
        return Some(Admitted {
            decision: Decision::Refuse(CloseCode::NotPaired),
            mark: None,
            session: None,
            row: None,
            pending_admit: None,
        });
    }
    // A pairing session is for a code made for a new device, or for a computer of the
    // machine's account joining it, which the account directory vouches for.
    let outstanding = sealed.account_directory().is_some()
        || app.pairing().has_outstanding().await.unwrap_or(false);
    if !outstanding {
        return Some(Admitted {
            decision: Decision::Refuse(CloseCode::NotPaired),
            mark: None,
            session: None,
            row: None,
            pending_admit: None,
        });
    }
    let Some(session) = sealed.registry().admit_pairing(control) else {
        return Some(busy());
    };
    Some(Admitted {
        decision: Decision::Accept {
            kind: AcceptKind::Pairing,
            ticket: None,
        },
        mark: Some(MarkKind::Pairing),
        session: Some(session),
        row: None,
        pending_admit: None,
    })
}

fn busy() -> Admitted {
    Admitted {
        decision: Decision::Refuse(CloseCode::Busy),
        mark: Some(MarkKind::Declined),
        session: None,
        row: None,
        pending_admit: None,
    }
}
