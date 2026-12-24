//! HTTP/3 QUIC and WebTransport listener with QUIC connection migration enabled.
//!
//! Coexists with the HTTP/1.1 WebSocket listener on `--listen` so clients negotiate HTTP/3
//! WebTransport when available and fall back seamlessly to `WebSockets` on restrictive networks.
//! Logical device sessions run on independent WebTransport bidirectional streams carrying
//! length-prefixed frames (`[kind: u8][len: u32be][payload]`), eliminating cross-stream TCP
//! head-of-line blocking and preserving active streams across UDP address migration.

use std::collections::HashMap;
use std::future::Future;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use opensecond_identity::MachineId;
use tokio::sync::{Mutex, Notify};

use crate::ServeError;
use crate::gateway::{self, ClientAddr};
use crate::server::{Front, MAX_HEAD};

/// WebTransport frame kind: UTF-8 JSON control message (`ticket`, `drain`, `close`).
pub const WT_FRAME_CONTROL: u8 = 0x01;
/// WebTransport frame kind: raw sealed binary payload bytes.
pub const WT_FRAME_DATA: u8 = 0x02;
/// WebTransport frame kind: keepalive ping.
pub const WT_FRAME_PING: u8 = 0x03;
/// WebTransport frame kind: keepalive pong.
pub const WT_FRAME_PONG: u8 = 0x04;

/// Maximum payload bytes allowed in a single WebTransport frame (matches WebSocket `MAX_MESSAGE`).
pub const WT_MAX_FRAME_LEN: usize = 65_536;

/// HTTP/3 unidirectional stream types (RFC 9114 / RFC 9204).
const H3_UNI_CONTROL: u64 = 0x00;
/// HTTP/3 frame types.
const H3_FRAME_DATA: u64 = 0x00;
const H3_FRAME_HEADERS: u64 = 0x01;
const H3_FRAME_SETTINGS: u64 = 0x04;
/// WebTransport bidirectional stream indicator (draft-ietf-webtrans-http3).
const H3_WT_BIDI_STREAM: u64 = 0x41;

/// HTTP/3 SETTINGS identifiers.
const SETTINGS_QPACK_MAX_TABLE_CAPACITY: u64 = 0x01;
const SETTINGS_QPACK_BLOCKED_STREAMS: u64 = 0x07;
const SETTINGS_ENABLE_CONNECT_PROTOCOL: u64 = 0x08;
const SETTINGS_H3_DATAGRAM: u64 = 0x33;
const SETTINGS_ENABLE_WEBTRANSPORT: u64 = 0x2b60_3742;
const SETTINGS_WEBTRANSPORT_MAX_SESSIONS: u64 = 0xc671_706a;

/// Maximum concurrent bidirectional streams per QUIC connection.
const MAX_BIDI_STREAMS: u32 = 256;
/// Maximum concurrent unidirectional streams per QUIC connection.
const MAX_UNI_STREAMS: u32 = 64;
/// QUIC keepalive interval.
const KEEP_ALIVE: Duration = Duration::from_secs(20);
/// QUIC max idle timeout.
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
/// How long an incoming `WEBTRANSPORT_STREAM` waits for its `CONNECT` session to register.
const SESSION_WAIT: Duration = Duration::from_secs(2);
/// Graceful drain wait at shutdown.
const SHUTDOWN_GRACE: Duration = Duration::from_secs(10);

/// Builds a `quinn::ServerConfig` with QUIC connection migration explicitly enabled.
#[must_use]
pub fn server_config(crypto: Arc<quinn::crypto::rustls::QuicServerConfig>) -> quinn::ServerConfig {
    let mut config = quinn::ServerConfig::with_crypto(crypto);
    config.migration(true);
    let mut transport = quinn::TransportConfig::default();
    transport.max_concurrent_bidi_streams(MAX_BIDI_STREAMS.into());
    transport.max_concurrent_uni_streams(MAX_UNI_STREAMS.into());
    transport.keep_alive_interval(Some(KEEP_ALIVE));
    if let Ok(timeout) = IDLE_TIMEOUT.try_into() {
        transport.max_idle_timeout(Some(timeout));
    }
    transport.datagram_receive_buffer_size(Some(65_536));
    config.transport_config(Arc::new(transport));
    config
}

/// Binds a UDP socket and starts a QUIC server endpoint on `address`.
///
/// # Errors
///
/// [`ServeError::Bind`] if binding the UDP socket fails.
pub fn bind(
    address: SocketAddr,
    crypto: Arc<quinn::crypto::rustls::QuicServerConfig>,
) -> Result<quinn::Endpoint, ServeError> {
    let config = server_config(crypto);
    quinn::Endpoint::server(config, address).map_err(|source| ServeError::Bind { address, source })
}

/// Serves HTTP/3 and WebTransport sessions for `front` on `endpoint` until `stop` resolves.
pub async fn serve(endpoint: quinn::Endpoint, front: Arc<Front>, stop: impl Future<Output = ()>) {
    let mut stop = std::pin::pin!(stop);
    loop {
        let incoming = tokio::select! {
            () = &mut stop => break,
            incoming = endpoint.accept() => incoming,
        };
        let Some(incoming) = incoming else {
            break;
        };
        let front = Arc::clone(&front);
        tokio::spawn(async move {
            let Ok(connection) = incoming.await else {
                return;
            };
            serve_connection(connection, front).await;
        });
    }
    endpoint.close(0_u32.into(), b"shutting down");
    drop(tokio::time::timeout(SHUTDOWN_GRACE, endpoint.wait_idle()).await);
}

/// Active WebTransport sessions registered on one QUIC connection, keyed by CONNECT stream ID.
#[derive(Default)]
struct WtSessions {
    map: Mutex<HashMap<u64, MachineId>>,
    notify: Notify,
}

impl WtSessions {
    async fn insert(&self, session_id: u64, machine_id: MachineId) {
        self.map.lock().await.insert(session_id, machine_id);
        self.notify.notify_waiters();
    }

    async fn remove(&self, session_id: u64) {
        self.map.lock().await.remove(&session_id);
    }

    async fn wait_for(&self, session_id: u64, timeout: Duration) -> Option<MachineId> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let notified = self.notify.notified();
            if let Some(id) = self.map.lock().await.get(&session_id).copied() {
                return Some(id);
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep_until(deadline) => return None,
            }
        }
    }
}

async fn serve_connection(connection: quinn::Connection, front: Arc<Front>) {
    let peer = connection.remote_address();
    // Open server HTTP/3 control stream and advertise WebTransport + Extended CONNECT support.
    if let Ok(mut ctrl) = connection.open_uni().await {
        let mut settings = Vec::with_capacity(64);
        write_varint(H3_UNI_CONTROL, &mut settings);
        let mut body = Vec::with_capacity(48);
        for (id, val) in [
            (SETTINGS_QPACK_MAX_TABLE_CAPACITY, 0),
            (SETTINGS_QPACK_BLOCKED_STREAMS, 0),
            (SETTINGS_ENABLE_CONNECT_PROTOCOL, 1),
            (SETTINGS_H3_DATAGRAM, 1),
            (SETTINGS_ENABLE_WEBTRANSPORT, 1),
            (SETTINGS_WEBTRANSPORT_MAX_SESSIONS, 64),
        ] {
            write_varint(id, &mut body);
            write_varint(val, &mut body);
        }
        write_varint(H3_FRAME_SETTINGS, &mut settings);
        write_varint(body.len() as u64, &mut settings);
        settings.extend_from_slice(&body);
        drop(ctrl.write_all(&settings).await);
    }

    let sessions = Arc::new(WtSessions::default());
    let uni_conn = connection.clone();
    let uni_task = tokio::spawn(async move {
        // Drain client unidirectional streams (control SETTINGS, QPACK, GREASE) without failing.
        while let Ok(mut recv) = uni_conn.accept_uni().await {
            tokio::spawn(async move {
                let mut sink = [0_u8; 512];
                while let Ok(Some(_)) = recv.read(&mut sink).await {}
            });
        }
    });

    while let Ok((send, recv)) = connection.accept_bi().await {
        let front = Arc::clone(&front);
        let sessions = Arc::clone(&sessions);
        tokio::spawn(async move {
            handle_bidi_stream(send, recv, peer, front, sessions).await;
        });
    }
    uni_task.abort();
}

async fn handle_bidi_stream(
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    peer: SocketAddr,
    front: Arc<Front>,
    sessions: Arc<WtSessions>,
) {
    let Ok(first) = read_varint(&mut recv).await else {
        return;
    };
    if first == H3_WT_BIDI_STREAM {
        let Ok(session_id) = read_varint(&mut recv).await else {
            return;
        };
        let Some(machine_id) = sessions.wait_for(session_id, SESSION_WAIT).await else {
            drop(send.reset(0x0101_u32.into()));
            return;
        };
        let Some(gateway) = front.gateway.clone() else {
            drop(send.reset(0x0101_u32.into()));
            return;
        };
        let client = ClientAddr::of(peer.ip());
        gateway
            .run_webtransport_stream(machine_id, send, recv, client)
            .await;
        return;
    }

    if first != H3_FRAME_HEADERS {
        reply_and_finish(&mut send, 400, None, Some(b"{\"error\":\"bad frame\"}")).await;
        return;
    }

    let Ok(len) = read_varint(&mut recv).await else {
        return;
    };
    let Ok(header_len) = usize::try_from(len) else {
        return;
    };
    if header_len > MAX_HEAD {
        front.metrics.refused("431");
        reply_and_finish(
            &mut send,
            431,
            Some("application/json"),
            Some(br#"{"error":"The request's head is too large."}"#),
        )
        .await;
        return;
    }
    let mut block = vec![0_u8; header_len];
    if recv.read_exact(&mut block).await.is_err() {
        return;
    }
    let Ok(headers) = decode_qpack_headers(&block) else {
        reply_and_finish(
            &mut send,
            400,
            Some("application/json"),
            Some(br#"{"error":"Malformed headers."}"#),
        )
        .await;
        return;
    };

    let method = find_header(&headers, ":method").unwrap_or("");
    let path = find_header(&headers, ":path").unwrap_or("/");
    let path_only = path.split('?').next().unwrap_or(path);
    let protocol = find_header(&headers, ":protocol");

    if method == "CONNECT" && protocol == Some("webtransport") {
        handle_webtransport_connect(send, recv, peer, path_only, front, sessions).await;
        return;
    }

    if path_only == "/ping" || path_only == "/health" {
        if method == "GET" || method == "HEAD" {
            let body = (method == "GET").then_some(br#"{"ok":true}"#.as_slice());
            reply_and_finish(&mut send, 200, Some("application/json"), body).await;
        } else {
            reply_and_finish(
                &mut send,
                405,
                Some("application/json"),
                Some(br#"{"error":"Method not allowed."}"#),
            )
            .await;
        }
        return;
    }

    front.metrics.refused("404");
    reply_and_finish(
        &mut send,
        404,
        Some("application/json"),
        Some(br#"{"error":"The relay has no such path."}"#),
    )
    .await;
}

async fn reply_and_finish(
    send: &mut quinn::SendStream,
    status: u16,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) {
    drop(write_h3_response(send, status, content_type, body).await);
    drop(send.finish());
}

async fn handle_webtransport_connect(
    mut send: quinn::SendStream,
    mut recv: quinn::RecvStream,
    peer: SocketAddr,
    path: &str,
    front: Arc<Front>,
    sessions: Arc<WtSessions>,
) {
    let Some(gateway) = front.gateway.clone() else {
        front.metrics.refused("404");
        drop(
            write_h3_response(
                &mut send,
                404,
                Some("application/json"),
                Some(br#"{"error":"The relay has no such path."}"#),
            )
            .await,
        );
        drop(send.finish());
        return;
    };
    let machine_id = match gateway::route(path) {
        Some(gateway::GatewayRoute::Sealed(id)) => id,
        Some(gateway::GatewayRoute::Uplink) => {
            front.metrics.refused("405");
            drop(
                write_h3_response(
                    &mut send,
                    405,
                    Some("application/json"),
                    Some(br#"{"error":"Method not allowed."}"#),
                )
                .await,
            );
            drop(send.finish());
            return;
        }
        Some(gateway::GatewayRoute::BadId) | None => {
            front.metrics.refused("404");
            drop(
                write_h3_response(
                    &mut send,
                    404,
                    Some("application/json"),
                    Some(br#"{"error":"The relay has no such path."}"#),
                )
                .await,
            );
            drop(send.finish());
            return;
        }
    };
    let client = ClientAddr::of(peer.ip());
    if gateway.may_handshake(client).is_err() {
        front.metrics.limit_hit("failed-handshakes");
        front.metrics.refused("429");
        drop(
            write_h3_response(
                &mut send,
                429,
                Some("application/json"),
                Some(
                    br#"{"error":"Too many failed attempts from this address; try again later."}"#,
                ),
            )
            .await,
        );
        drop(send.finish());
        return;
    }

    let session_id = u64::from(recv.id());
    sessions.insert(session_id, machine_id).await;
    if write_h3_wt_accept(&mut send).await.is_err() {
        sessions.remove(session_id).await;
        return;
    }

    // Hold the CONNECT stream open for the lifetime of the WebTransport session.
    let mut drain_buf = [0_u8; 256];
    while let Ok(Some(_)) = recv.read(&mut drain_buf).await {}
    sessions.remove(session_id).await;
    drop(send.finish());
}

/// Encodes one WebTransport application frame: `[kind: u8][length: u32be][payload]`.
///
/// # Errors
///
/// Returns `Err(())` when `payload.len() > WT_MAX_FRAME_LEN`.
pub(crate) fn encode_wt_frame(kind: u8, payload: &[u8]) -> Result<Vec<u8>, ()> {
    if payload.len() > WT_MAX_FRAME_LEN {
        return Err(());
    }
    let len = u32::try_from(payload.len()).map_err(|_| ())?;
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(payload);
    Ok(out)
}

/// Reads one WebTransport application frame from `recv`, returning `None` on clean EOF.
///
/// # Errors
///
/// Returns an `std::io::Error` if the stream fails or a frame exceeds [`WT_MAX_FRAME_LEN`].
pub(crate) async fn read_wt_frame(
    recv: &mut quinn::RecvStream,
) -> std::io::Result<Option<(u8, Vec<u8>)>> {
    let mut head = [0_u8; 5];
    match recv.read_exact(&mut head).await {
        Ok(()) => {}
        Err(quinn::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(err) => return Err(std::io::Error::other(err)),
    }
    let kind = head[0];
    let len = usize::try_from(u32::from_be_bytes([head[1], head[2], head[3], head[4]]))
        .map_err(|_| std::io::Error::new(std::io::ErrorKind::InvalidData, "frame too large"))?;
    if len > WT_MAX_FRAME_LEN {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "frame exceeds WT_MAX_FRAME_LEN",
        ));
    }
    let mut payload = vec![0_u8; len];
    if len > 0 {
        recv.read_exact(&mut payload)
            .await
            .map_err(std::io::Error::other)?;
    }
    Ok(Some((kind, payload)))
}

/// Encodes an unsigned 62-bit QUIC variable-length integer (RFC 9000 Section 16).
pub(crate) fn write_varint(value: u64, out: &mut Vec<u8>) {
    if value < (1 << 6) {
        #[expect(clippy::cast_possible_truncation, reason = "value < 64 fits in u8")]
        out.push(value as u8);
    } else if value < (1 << 14) {
        #[expect(clippy::cast_possible_truncation, reason = "value < 2^14 fits in u16")]
        let v = (value as u16) | 0x4000;
        out.extend_from_slice(&v.to_be_bytes());
    } else if value < (1 << 30) {
        #[expect(clippy::cast_possible_truncation, reason = "value < 2^30 fits in u32")]
        let v = (value as u32) | 0x8000_0000;
        out.extend_from_slice(&v.to_be_bytes());
    } else {
        let v = (value & 0x3fff_ffff_ffff_ffff) | 0xc000_0000_0000_0000;
        out.extend_from_slice(&v.to_be_bytes());
    }
}

/// Reads an unsigned 62-bit QUIC variable-length integer from `recv`.
async fn read_varint(recv: &mut quinn::RecvStream) -> std::io::Result<u64> {
    let mut first = [0_u8; 1];
    recv.read_exact(&mut first)
        .await
        .map_err(std::io::Error::other)?;
    let prefix = first[0] >> 6;
    let len = 1_usize << prefix;
    let mut buf = [0_u8; 8];
    buf[0] = first[0] & 0x3f;
    if len > 1 {
        recv.read_exact(&mut buf[1..len])
            .await
            .map_err(std::io::Error::other)?;
    }
    let mut value = 0_u64;
    for byte in &buf[..len] {
        value = (value << 8) | u64::from(*byte);
    }
    Ok(value)
}

fn find_header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(name))
        .map(|(_, v)| v.as_str())
}

async fn write_h3_wt_accept(send: &mut quinn::SendStream) -> std::io::Result<()> {
    let mut block = vec![0x00, 0x00]; // Required Insert Count = 0, Delta Base = 0
    // Static index 25: :status 200
    block.push(0xc0 | 0x19);
    // Literal field line with literal name: sec-webtransport-http3-draft: draft02
    push_qpack_literal(&mut block, "sec-webtransport-http3-draft", "draft02");
    write_h3_frame(send, H3_FRAME_HEADERS, &block).await
}

async fn write_h3_response(
    send: &mut quinn::SendStream,
    status: u16,
    content_type: Option<&str>,
    body: Option<&[u8]>,
) -> std::io::Result<()> {
    let mut block = vec![0x00, 0x00]; // Required Insert Count = 0, Delta Base = 0
    match status {
        200 => block.push(0xc0 | 0x19),
        404 => block.push(0xc0 | 0x1b),
        _ => push_qpack_literal(&mut block, ":status", &status.to_string()),
    }
    if let Some(ct) = content_type {
        push_qpack_literal(&mut block, "content-type", ct);
    }
    write_h3_frame(send, H3_FRAME_HEADERS, &block).await?;
    if let Some(body) = body {
        write_h3_frame(send, H3_FRAME_DATA, body).await?;
    }
    Ok(())
}

async fn write_h3_frame(
    send: &mut quinn::SendStream,
    frame_type: u64,
    payload: &[u8],
) -> std::io::Result<()> {
    let mut buf = Vec::with_capacity(16 + payload.len());
    write_varint(frame_type, &mut buf);
    write_varint(payload.len() as u64, &mut buf);
    buf.extend_from_slice(payload);
    send.write_all(&buf).await.map_err(std::io::Error::other)
}

fn push_qpack_literal(out: &mut Vec<u8>, name: &str, value: &str) {
    // 001 N(0) H(0) NameLen(3-bit prefix)
    push_qpack_int(out, 0x20, 3, name.len());
    out.extend_from_slice(name.as_bytes());
    // H(0) ValueLen(7-bit prefix)
    push_qpack_int(out, 0x00, 7, value.len());
    out.extend_from_slice(value.as_bytes());
}

fn push_qpack_int(out: &mut Vec<u8>, first_bits: u8, prefix: u8, mut value: usize) {
    let max_prefix = (1_usize << prefix) - 1;
    if value < max_prefix {
        #[expect(clippy::cast_possible_truncation, reason = "value < max_prefix <= 127")]
        out.push(first_bits | (value as u8));
        return;
    }
    #[expect(clippy::cast_possible_truncation, reason = "max_prefix <= 127")]
    out.push(first_bits | (max_prefix as u8));
    value -= max_prefix;
    while value >= 128 {
        #[expect(clippy::cast_possible_truncation, reason = "masked to 7 bits")]
        out.push(((value & 0x7f) as u8) | 0x80);
        value >>= 7;
    }
    #[expect(clippy::cast_possible_truncation, reason = "value < 128")]
    out.push(value as u8);
}

/// Static QPACK table entries used by HTTP/3 requests and WebTransport Extended CONNECT.
fn qpack_static(index: usize) -> Option<(&'static str, &'static str)> {
    Some(match index {
        0 => (":authority", ""),
        1 => (":path", "/"),
        15 => (":method", "CONNECT"),
        17 => (":method", "GET"),
        18 => (":method", "HEAD"),
        20 => (":method", "POST"),
        22 => (":scheme", "http"),
        23 => (":scheme", "https"),
        24 => (":status", "103"),
        25 => (":status", "200"),
        27 => (":status", "404"),
        29 => (":status", "500"),
        46 => ("content-type", "application/json"),
        90 => ("origin", ""),
        95 => ("user-agent", ""),
        _ => return None,
    })
}

/// Decodes a QPACK header block with Required Insert Count = 0 (static table + literals).
fn decode_qpack_headers(bytes: &[u8]) -> Result<Vec<(String, String)>, ()> {
    let mut pos = 0;
    let ric = read_qpack_int(bytes, &mut pos, 8)?;
    if ric != 0 {
        return Err(());
    }
    let _delta_base = read_qpack_int(bytes, &mut pos, 7)?;
    let mut out = Vec::new();
    while pos < bytes.len() {
        let first = bytes[pos];
        if (first & 0x80) != 0 {
            // Indexed Field Line: 1 T(1) Index(6+)
            let is_static = (first & 0x40) != 0;
            if !is_static {
                return Err(());
            }
            let idx = read_qpack_int(bytes, &mut pos, 6)?;
            if let Some((k, v)) = qpack_static(idx) {
                out.push((k.to_owned(), v.to_owned()));
            }
        } else if (first & 0x40) != 0 {
            // Literal Field Line With Name Reference: 01 N(1) T(1) NameIndex(4+)
            let is_static = (first & 0x10) != 0;
            if !is_static {
                return Err(());
            }
            let idx = read_qpack_int(bytes, &mut pos, 4)?;
            let value = read_qpack_string(bytes, &mut pos, 7)?;
            if let Some((k, _)) = qpack_static(idx) {
                out.push((k.to_owned(), value));
            }
        } else if (first & 0x20) != 0 {
            // Literal Field Line With Literal Name: 001 N(1) H(1) NameLen(3+)
            let name = read_qpack_string(bytes, &mut pos, 3)?;
            let value = read_qpack_string(bytes, &mut pos, 7)?;
            out.push((name, value));
        } else {
            return Err(());
        }
    }
    Ok(out)
}

fn read_qpack_int(bytes: &[u8], pos: &mut usize, prefix: u8) -> Result<usize, ()> {
    let first = *bytes.get(*pos).ok_or(())?;
    *pos += 1;
    let mask = (1_usize << prefix) - 1;
    #[expect(clippy::cast_possible_truncation, reason = "mask <= 255")]
    let mut value = usize::from(first & (mask as u8));
    if value < mask {
        return Ok(value);
    }
    let mut shift = 0_u32;
    loop {
        let next = *bytes.get(*pos).ok_or(())?;
        *pos += 1;
        value = value
            .checked_add(usize::from(next & 0x7f).checked_shl(shift).ok_or(())?)
            .ok_or(())?;
        if (next & 0x80) == 0 {
            return Ok(value);
        }
        shift = shift.checked_add(7).ok_or(())?;
        if shift > 28 {
            return Err(());
        }
    }
}

fn read_qpack_string(bytes: &[u8], pos: &mut usize, prefix: u8) -> Result<String, ()> {
    let first = *bytes.get(*pos).ok_or(())?;
    let huffman_bit = 1_u8 << prefix;
    let is_huffman = (first & huffman_bit) != 0;
    let len = read_qpack_int(bytes, pos, prefix)?;
    let end = pos.checked_add(len).ok_or(())?;
    let slice = bytes.get(*pos..end).ok_or(())?;
    *pos = end;
    let decoded = if is_huffman {
        decode_huffman(slice)?
    } else {
        slice.to_vec()
    };
    String::from_utf8(decoded).map_err(|_| ())
}

/// Decodes RFC 7541 Appendix B Huffman codes using the complete 256-symbol table.
fn decode_huffman(input: &[u8]) -> Result<Vec<u8>, ()> {
    let mut out = Vec::with_capacity(input.len());
    let mut bits = 0_u64;
    let mut count = 0_u32;
    for &byte in input {
        bits = (bits << 8) | u64::from(byte);
        count += 8;
        while count >= 5 {
            let Some((sym, len)) = match_huffman_prefix(bits, count) else {
                break;
            };
            out.push(sym);
            count -= len;
            bits &= (1_u64 << count) - 1;
        }
        // Every RFC 7541 symbol is 5..=30 bits; >= 30 unmatched bits means the forbidden
        // 30-bit EOS symbol (or invalid bit sequence) was encountered.
        if count >= 30 {
            return Err(());
        }
    }
    // Remaining bits must be an EOS prefix (all 1s) of at most 7 bits.
    if count > 7 || (count > 0 && bits != (1_u64 << count) - 1) {
        return Err(());
    }
    Ok(out)
}

/// Complete RFC 7541 Appendix B Huffman codes indexed by byte value (0..=255).
const HUFFMAN_CODES: [u32; 256] = [
    0x1ff8,
    0x7f_ffd8,
    0xfff_ffe2,
    0xfff_ffe3,
    0xfff_ffe4,
    0xfff_ffe5,
    0xfff_ffe6,
    0xfff_ffe7,
    0xfff_ffe8,
    0xff_ffea,
    0x3fff_fffc,
    0xfff_ffe9,
    0xfff_ffea,
    0x3fff_fffd,
    0xfff_ffeb,
    0xfff_ffec,
    0xfff_ffed,
    0xfff_ffee,
    0xfff_ffef,
    0xfff_fff0,
    0xfff_fff1,
    0xfff_fff2,
    0x3fff_fffe,
    0xfff_fff3,
    0xfff_fff4,
    0xfff_fff5,
    0xfff_fff6,
    0xfff_fff7,
    0xfff_fff8,
    0xfff_fff9,
    0xfff_fffa,
    0xfff_fffb,
    0x14,
    0x3f8,
    0x3f9,
    0xffa,
    0x1ff9,
    0x15,
    0xf8,
    0x7fa,
    0x3fa,
    0x3fb,
    0xf9,
    0x7fb,
    0xfa,
    0x16,
    0x17,
    0x18,
    0x0,
    0x1,
    0x2,
    0x19,
    0x1a,
    0x1b,
    0x1c,
    0x1d,
    0x1e,
    0x1f,
    0x5c,
    0xfb,
    0x7ffc,
    0x20,
    0xffb,
    0x3fc,
    0x1ffa,
    0x21,
    0x5d,
    0x5e,
    0x5f,
    0x60,
    0x61,
    0x62,
    0x63,
    0x64,
    0x65,
    0x66,
    0x67,
    0x68,
    0x69,
    0x6a,
    0x6b,
    0x6c,
    0x6d,
    0x6e,
    0x6f,
    0x70,
    0x71,
    0x72,
    0xfc,
    0x73,
    0xfd,
    0x1ffb,
    0x7_fff0,
    0x1ffc,
    0x3ffc,
    0x22,
    0x7ffd,
    0x3,
    0x23,
    0x4,
    0x24,
    0x5,
    0x25,
    0x26,
    0x27,
    0x6,
    0x74,
    0x75,
    0x28,
    0x29,
    0x2a,
    0x7,
    0x2b,
    0x76,
    0x2c,
    0x8,
    0x9,
    0x2d,
    0x77,
    0x78,
    0x79,
    0x7a,
    0x7b,
    0x7ffe,
    0x7fc,
    0x3ffd,
    0x1ffd,
    0xfff_fffc,
    0xf_ffe6,
    0x3f_ffd2,
    0xf_ffe7,
    0xf_ffe8,
    0x3f_ffd3,
    0x3f_ffd4,
    0x3f_ffd5,
    0x7f_ffd9,
    0x3f_ffd6,
    0x7f_ffda,
    0x7f_ffdb,
    0x7f_ffdc,
    0x7f_ffdd,
    0x7f_ffde,
    0xff_ffeb,
    0x7f_ffdf,
    0xff_ffec,
    0xff_ffed,
    0x3f_ffd7,
    0x7f_ffe0,
    0xff_ffee,
    0x7f_ffe1,
    0x7f_ffe2,
    0x7f_ffe3,
    0x7f_ffe4,
    0x1f_ffdc,
    0x3f_ffd8,
    0x7f_ffe5,
    0x3f_ffd9,
    0x7f_ffe6,
    0x7f_ffe7,
    0xff_ffef,
    0x3f_ffda,
    0x1f_ffdd,
    0xf_ffe9,
    0x3f_ffdb,
    0x3f_ffdc,
    0x7f_ffe8,
    0x7f_ffe9,
    0x1f_ffde,
    0x7f_ffea,
    0x3f_ffdd,
    0x3f_ffde,
    0xff_fff0,
    0x1f_ffdf,
    0x3f_ffdf,
    0x7f_ffeb,
    0x7f_ffec,
    0x1f_ffe0,
    0x1f_ffe1,
    0x3f_ffe0,
    0x1f_ffe2,
    0x7f_ffed,
    0x3f_ffe1,
    0x7f_ffee,
    0x7f_ffef,
    0xf_ffea,
    0x3f_ffe2,
    0x3f_ffe3,
    0x3f_ffe4,
    0x7f_fff0,
    0x3f_ffe5,
    0x3f_ffe6,
    0x7f_fff1,
    0x3ff_ffe0,
    0x3ff_ffe1,
    0xf_ffeb,
    0x7_fff1,
    0x3f_ffe7,
    0x7f_fff2,
    0x3f_ffe8,
    0x1ff_ffec,
    0x3ff_ffe2,
    0x3ff_ffe3,
    0x3ff_ffe4,
    0x7ff_ffde,
    0x7ff_ffdf,
    0x3ff_ffe5,
    0xff_fff1,
    0x1ff_ffed,
    0x7_fff2,
    0x1f_ffe3,
    0x3ff_ffe6,
    0x7ff_ffe0,
    0x7ff_ffe1,
    0x3ff_ffe7,
    0x7ff_ffe2,
    0xff_fff2,
    0x1f_ffe4,
    0x1f_ffe5,
    0x3ff_ffe8,
    0x3ff_ffe9,
    0xfff_fffd,
    0x7ff_ffe3,
    0x7ff_ffe4,
    0x7ff_ffe5,
    0xf_ffec,
    0xff_fff3,
    0xf_ffed,
    0x1f_ffe6,
    0x3f_ffe9,
    0x1f_ffe7,
    0x1f_ffe8,
    0x7f_fff3,
    0x3f_ffea,
    0x3f_ffeb,
    0x1ff_ffee,
    0x1ff_ffef,
    0xff_fff4,
    0xff_fff5,
    0x3ff_ffea,
    0x7f_fff4,
    0x3ff_ffeb,
    0x7ff_ffe6,
    0x3ff_ffec,
    0x3ff_ffed,
    0x7ff_ffe7,
    0x7ff_ffe8,
    0x7ff_ffe9,
    0x7ff_ffea,
    0x7ff_ffeb,
    0xfff_fffe,
    0x7ff_ffec,
    0x7ff_ffed,
    0x7ff_ffee,
    0x7ff_ffef,
    0x7ff_fff0,
    0x3ff_ffee,
];

/// Complete RFC 7541 Appendix B Huffman bit lengths (5..=30) indexed by byte value (0..=255).
const HUFFMAN_LENGTHS: [u8; 256] = [
    13, 23, 28, 28, 28, 28, 28, 28, 28, 24, 30, 28, 28, 30, 28, 28, 28, 28, 28, 28, 28, 28, 30, 28,
    28, 28, 28, 28, 28, 28, 28, 28, 6, 10, 10, 12, 13, 6, 8, 11, 10, 10, 8, 11, 8, 6, 6, 6, 5, 5,
    5, 6, 6, 6, 6, 6, 6, 6, 7, 8, 15, 6, 12, 10, 13, 6, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7, 7,
    7, 7, 7, 7, 7, 7, 7, 7, 8, 7, 8, 13, 19, 13, 14, 6, 15, 5, 6, 5, 6, 5, 6, 6, 6, 5, 7, 7, 6, 6,
    6, 5, 6, 7, 6, 5, 5, 6, 7, 7, 7, 7, 7, 15, 11, 14, 13, 28, 20, 22, 20, 20, 22, 22, 22, 23, 22,
    23, 23, 23, 23, 23, 24, 23, 24, 24, 22, 23, 24, 23, 23, 23, 23, 21, 22, 23, 22, 23, 23, 24, 22,
    21, 20, 22, 22, 23, 23, 21, 23, 22, 22, 24, 21, 22, 23, 23, 21, 21, 22, 21, 23, 22, 23, 23, 20,
    22, 22, 22, 23, 22, 22, 23, 26, 26, 20, 19, 22, 23, 22, 25, 26, 26, 26, 27, 27, 26, 24, 25, 19,
    21, 26, 27, 27, 26, 27, 24, 21, 21, 26, 26, 28, 27, 27, 27, 20, 24, 20, 21, 22, 21, 21, 23, 22,
    22, 25, 25, 24, 24, 26, 23, 26, 27, 26, 26, 27, 27, 27, 27, 27, 28, 27, 27, 27, 27, 27, 26,
];

fn match_huffman_prefix(bits: u64, count: u32) -> Option<(u8, u32)> {
    for sym in 0..256_usize {
        let len = u32::from(HUFFMAN_LENGTHS[sym]);
        if count >= len && (bits >> (count - len)) == u64::from(HUFFMAN_CODES[sym]) {
            #[expect(clippy::cast_possible_truncation, reason = "sym is in 0..256")]
            return Some((sym as u8, len));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn varints_roundtrip_across_all_widths() {
        for value in [
            0_u64,
            1,
            63,
            64,
            16_383,
            16_384,
            1_073_741_823,
            1_073_741_824,
        ] {
            let mut buf = Vec::new();
            write_varint(value, &mut buf);
            let len = 1_usize << (buf[0] >> 6);
            assert_eq!(buf.len(), len);
            let mut decoded = u64::from(buf[0] & 0x3f);
            for b in &buf[1..] {
                decoded = (decoded << 8) | u64::from(*b);
            }
            assert_eq!(decoded, value);
        }
    }

    #[test]
    fn qpack_decodes_static_literal_and_huffman_headers() {
        let mut block = vec![0x00, 0x00];
        // :method CONNECT (static 15)
        block.push(0xc0 | 15);
        // :protocol webtransport (literal)
        push_qpack_literal(&mut block, ":protocol", "webtransport");
        // :path /health (name ref static 1, literal value)
        block.push(0x50 | 1);
        push_qpack_int(&mut block, 0x00, 7, 7);
        block.extend_from_slice(b"/health");
        let headers = decode_qpack_headers(&block).unwrap();
        assert_eq!(find_header(&headers, ":method"), Some("CONNECT"));
        assert_eq!(find_header(&headers, ":protocol"), Some("webtransport"));
        assert_eq!(find_header(&headers, ":path"), Some("/health"));

        // RFC 7541 Huffman example: "www.example.com" -> f1e3 c2e5 f23a 6ba0 ab90 f4ff
        let huff = [
            0xf1, 0xe3, 0xc2, 0xe5, 0xf2, 0x3a, 0x6b, 0xa0, 0xab, 0x90, 0xf4, 0xff,
        ];
        assert_eq!(decode_huffman(&huff).unwrap(), b"www.example.com");
    }

    fn encode_huffman(input: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut bits = 0_u64;
        let mut count = 0_u32;
        for &sym in input {
            let len = u32::from(HUFFMAN_LENGTHS[usize::from(sym)]);
            bits = (bits << len) | u64::from(HUFFMAN_CODES[usize::from(sym)]);
            count += len;
            while count >= 8 {
                count -= 8;
                #[expect(clippy::cast_possible_truncation, reason = "shifted to low 8 bits")]
                out.push((bits >> count) as u8);
                bits &= (1_u64 << count) - 1;
            }
        }
        if count > 0 {
            let pad = 8 - count;
            #[expect(clippy::cast_possible_truncation, reason = "padded to single byte")]
            out.push(((bits << pad) | ((1_u64 << pad) - 1)) as u8);
        }
        out
    }

    #[test]
    fn huffman_table_is_complete_prefix_free_and_roundtrips_all_256_symbols() {
        let mut intervals = Vec::with_capacity(256);
        let mut kraft_sum = 1_u64; // 30-bit EOS symbol
        for sym in 0..256_usize {
            let len = u32::from(HUFFMAN_LENGTHS[sym]);
            assert!((5..=30).contains(&len));
            let shift = 30 - len;
            let start = u64::from(HUFFMAN_CODES[sym]) << shift;
            let span = 1_u64 << shift;
            kraft_sum += span;
            intervals.push((start, start + span));
        }
        assert_eq!(kraft_sum, 1_u64 << 30);
        intervals.sort_unstable();
        let mut cursor = 0_u64;
        for (start, end) in intervals {
            assert_eq!(start, cursor, "gap or overlap in RFC 7541 Huffman table");
            cursor = end;
        }
        assert_eq!(cursor, (1_u64 << 30) - 1, "last slot must be 30-bit EOS");

        let all_bytes: Vec<u8> = (0_u8..=255_u8).collect();
        for &b in &all_bytes {
            let enc = encode_huffman(&[b]);
            assert_eq!(decode_huffman(&enc).unwrap(), vec![b], "byte {b:#04x}");
        }
        let enc_all = encode_huffman(&all_bytes);
        assert_eq!(decode_huffman(&enc_all).unwrap(), all_bytes);

        // Forbidden 30-bit EOS, overlong padding, and non-1 padding all fail cleanly.
        assert!(decode_huffman(&[0xff, 0xff, 0xff, 0xff]).is_err());
        assert!(decode_huffman(&[0x07, 0xff]).is_err());
        assert!(decode_huffman(&[0x06]).is_err());
    }

    #[test]
    fn qpack_decodes_browser_webtransport_connect_with_huffman_headers() {
        let push_huff_value = |out: &mut Vec<u8>, value: &str| {
            let enc = encode_huffman(value.as_bytes());
            push_qpack_int(out, 0x80, 7, enc.len());
            out.extend_from_slice(&enc);
        };
        let push_huff_literal = |out: &mut Vec<u8>, name: &str, value: &str| {
            let enc_name = encode_huffman(name.as_bytes());
            push_qpack_int(out, 0x28, 3, enc_name.len());
            out.extend_from_slice(&enc_name);
            push_huff_value(out, value);
        };
        let push_name_ref_huff = |out: &mut Vec<u8>, index: usize, value: &str| {
            push_qpack_int(out, 0x50, 4, index);
            push_huff_value(out, value);
        };

        let ua = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36";
        let sec_ch_ua = "\"Chromium\";v=\"132\"";
        let mut block = vec![0x00, 0x00];
        block.push(0xc0 | 15); // :method: CONNECT
        push_huff_literal(&mut block, ":protocol", "webtransport");
        block.push(0xc0 | 0x17); // :scheme: https
        push_name_ref_huff(&mut block, 0, "relay.example:443");
        push_name_ref_huff(&mut block, 1, "/v1/sealed/m-browser");
        push_name_ref_huff(&mut block, 90, "https://app.example");
        push_name_ref_huff(&mut block, 95, ua);
        push_huff_literal(&mut block, "sec-ch-ua", sec_ch_ua);

        let headers = decode_qpack_headers(&block).unwrap();
        assert_eq!(find_header(&headers, ":method"), Some("CONNECT"));
        assert_eq!(find_header(&headers, ":protocol"), Some("webtransport"));
        assert_eq!(find_header(&headers, ":scheme"), Some("https"));
        assert_eq!(
            find_header(&headers, ":authority"),
            Some("relay.example:443")
        );
        assert_eq!(find_header(&headers, ":path"), Some("/v1/sealed/m-browser"));
        assert_eq!(find_header(&headers, "origin"), Some("https://app.example"));
        assert_eq!(find_header(&headers, "user-agent"), Some(ua));
        assert_eq!(find_header(&headers, "sec-ch-ua"), Some(sec_ch_ua));
    }

    #[test]
    fn wt_frame_codec_enforces_size_limit() {
        let frame = encode_wt_frame(WT_FRAME_DATA, b"sealed").unwrap();
        assert_eq!(frame[0], WT_FRAME_DATA);
        assert_eq!(
            u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]),
            6
        );
        assert_eq!(&frame[5..], b"sealed");
        assert!(encode_wt_frame(WT_FRAME_DATA, &vec![0; WT_MAX_FRAME_LEN + 1]).is_err());
    }
}
