//! HTTP/3 QUIC and WebTransport tests: concurrent bidirectional stream multiplexing, live QUIC
//! connection migration (`rebind` mid-stream), and coexistence with HTTP/1.1 WebSocket fallback.

#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests assert directly"
)]

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use futures_util::io::{AsyncReadExt as _, AsyncWriteExt as _};
use opensecond_identity::RelayDomain;
use opensecond_relay::gateway::{AllowList, Gateway, GatewayConfig, Metrics};
use opensecond_relay::quic::{self, WT_FRAME_DATA, WT_FRAME_PING, WT_FRAME_PONG, WT_MAX_FRAME_LEN};
use opensecond_relay::server::{ClientHeader, Front, ProxySettings};
use opensecond_relay::sim::{self, Handshake};
use opensecond_relay::tls::{CertFiles, server_configs_polling};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};
use tokio::sync::oneshot;

use crate::support::{DOMAIN, key, timings};

struct Ca {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

impl Ca {
    fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        Self { issuer }
    }

    fn leaf(&self) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    fn h3_client_endpoint(&self) -> quinn::Endpoint {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.issuer.der().clone()).unwrap();
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut tls = rustls::ClientConfig::builder_with_provider(provider)
            .with_protocol_versions(&[&rustls::version::TLS13])
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        tls.alpn_protocols = vec![b"h3".to_vec()];
        let quic_crypto = quinn::crypto::rustls::QuicClientConfig::try_from(tls).unwrap();
        let mut client_cfg = quinn::ClientConfig::new(Arc::new(quic_crypto));
        let mut transport = quinn::TransportConfig::default();
        transport.keep_alive_interval(Some(Duration::from_secs(5)));
        client_cfg.transport_config(Arc::new(transport));
        let mut endpoint = quinn::Endpoint::client("127.0.0.1:0".parse().unwrap()).unwrap();
        endpoint.set_default_client_config(client_cfg);
        endpoint
    }

    fn http1_client(&self) -> Arc<rustls::ClientConfig> {
        let mut roots = rustls::RootCertStore::empty();
        roots.add(self.issuer.der().clone()).unwrap();
        #[expect(
            deprecated,
            reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
        )]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_root_certificates(roots)
            .with_no_client_auth();
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Arc::new(config)
    }
}

fn write_varint(value: u64, out: &mut Vec<u8>) {
    if value < (1 << 6) {
        out.push(u8::try_from(value).unwrap());
    } else if value < (1 << 14) {
        out.extend_from_slice(&(u16::try_from(value).unwrap() | 0x4000).to_be_bytes());
    } else if value < (1 << 30) {
        out.extend_from_slice(&(u32::try_from(value).unwrap() | 0x8000_0000).to_be_bytes());
    } else {
        out.extend_from_slice(
            &((value & 0x3fff_ffff_ffff_ffff) | 0xc000_0000_0000_0000).to_be_bytes(),
        );
    }
}

fn push_qpack_literal(out: &mut Vec<u8>, name: &str, value: &str) {
    push_qpack_int(out, 0x20, 3, name.len());
    out.extend_from_slice(name.as_bytes());
    push_qpack_int(out, 0x00, 7, value.len());
    out.extend_from_slice(value.as_bytes());
}

fn push_qpack_int(out: &mut Vec<u8>, first_bits: u8, prefix: u8, mut value: usize) {
    let max_prefix = (1_usize << prefix) - 1;
    if value < max_prefix {
        out.push(first_bits | u8::try_from(value).unwrap());
        return;
    }
    out.push(first_bits | u8::try_from(max_prefix).unwrap());
    value -= max_prefix;
    while value >= 128 {
        out.push(u8::try_from(value & 0x7f).unwrap() | 0x80);
        value >>= 7;
    }
    out.push(u8::try_from(value).unwrap());
}

fn encode_h3_headers(headers: &[(&str, &str)]) -> Vec<u8> {
    let mut block = vec![0x00, 0x00];
    for &(name, value) in headers {
        push_qpack_literal(&mut block, name, value);
    }
    let mut frame = Vec::with_capacity(block.len() + 8);
    write_varint(0x01, &mut frame);
    write_varint(block.len() as u64, &mut frame);
    frame.extend_from_slice(&block);
    frame
}

fn encode_wt_frame(kind: u8, payload: &[u8]) -> Vec<u8> {
    assert!(payload.len() <= WT_MAX_FRAME_LEN);
    let mut out = Vec::with_capacity(5 + payload.len());
    out.push(kind);
    out.extend_from_slice(&u32::try_from(payload.len()).unwrap().to_be_bytes());
    out.extend_from_slice(payload);
    out
}

async fn read_wt_frame(recv: &mut quinn::RecvStream) -> (u8, Vec<u8>) {
    let mut head = [0_u8; 5];
    recv.read_exact(&mut head).await.unwrap();
    let kind = head[0];
    let len = usize::try_from(u32::from_be_bytes([head[1], head[2], head[3], head[4]])).unwrap();
    let mut payload = vec![0_u8; len];
    if len > 0 {
        recv.read_exact(&mut payload).await.unwrap();
    }
    (kind, payload)
}

async fn open_wt_session(
    conn: &quinn::Connection,
    path: &str,
) -> (quinn::SendStream, quinn::RecvStream, u64) {
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    let session_id = u64::from(send.id());
    let req = encode_h3_headers(&[
        (":method", "CONNECT"),
        (":protocol", "webtransport"),
        (":scheme", "https"),
        (":authority", "localhost"),
        (":path", path),
    ]);
    send.write_all(&req).await.unwrap();
    // Read HTTP/3 HEADERS frame containing :status 200.
    let mut buf = [0_u8; 256];
    let n = recv.read(&mut buf).await.unwrap().expect("HEADERS reply");
    assert!(n >= 4 && buf[0] == 0x01, "expected H3 HEADERS frame");
    assert!(
        buf[..n].contains(&(0xc0 | 0x19)),
        "expected QPACK static :status 200"
    );
    (send, recv, session_id)
}

async fn open_wt_bidi(
    conn: &quinn::Connection,
    session_id: u64,
) -> (quinn::SendStream, quinn::RecvStream) {
    let (mut send, recv) = conn.open_bi().await.unwrap();
    let mut preamble = Vec::with_capacity(16);
    write_varint(0x41, &mut preamble);
    write_varint(session_id, &mut preamble);
    send.write_all(&preamble).await.unwrap();
    (send, recv)
}

async fn start_dual_stack_relay() -> (
    Ca,
    SocketAddr,
    SocketAddr,
    Arc<Front>,
    oneshot::Sender<()>,
    tempfile::TempDir,
) {
    let dir = tempfile::tempdir().unwrap();
    let files = CertFiles {
        cert: dir.path().join("cert.pem"),
        key: dir.path().join("key.pem"),
    };
    let ca = Ca::new();
    let (cert, cert_key) = ca.leaf();
    std::fs::write(&files.cert, cert).unwrap();
    std::fs::write(&files.key, cert_key).unwrap();
    let allow_list = dir.path().join("machines");
    std::fs::write(&allow_list, format!("{}\n", key(1).machine_id())).unwrap();

    let metrics = Arc::new(Metrics::default());
    let tls = server_configs_polling(files, Arc::clone(&metrics), Duration::from_secs(30)).unwrap();
    let mut config = GatewayConfig::new(DOMAIN.parse().unwrap(), 1 << 26);
    config.timings = timings();
    let gateway = Gateway::start(
        config,
        AllowList::open(allow_list).unwrap(),
        Arc::clone(&metrics),
    );
    let front = Arc::new(Front {
        gateway: Some(gateway),
        directory: None,
        directory_only: false,
        proxy: ProxySettings {
            trusted: Vec::new(),
            header: ClientHeader::None,
        },
        metrics,
    });
    let tcp = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let tcp_addr = tcp.local_addr().unwrap();
    let endpoint = quic::bind("127.0.0.1:0".parse().unwrap(), Arc::clone(&tls.quic)).unwrap();
    let quic_addr = endpoint.local_addr().unwrap();

    let (stop_tx, stop_rx) = oneshot::channel::<()>();
    let (watch_tx, watch_rx) = tokio::sync::watch::channel(false);
    let front_tcp = Arc::clone(&front);
    tokio::spawn(async move {
        opensecond_relay::server::serve(tcp, Some(tls.http1), front_tcp, async move {
            drop(stop_rx.await);
            watch_tx.send_replace(true);
        })
        .await;
    });
    let front_quic = Arc::clone(&front);
    let mut quic_rx = watch_rx;
    tokio::spawn(async move {
        quic::serve(endpoint, front_quic, async move {
            drop(quic_rx.wait_for(|done| *done).await);
        })
        .await;
    });

    (ca, tcp_addr, quic_addr, front, stop_tx, dir)
}

async fn connect_echo_machine(ca: &Ca, tcp_addr: SocketAddr) {
    let url = format!("wss://localhost:{}/v1/uplink", tcp_addr.port());
    let domain: RelayDomain = DOMAIN.parse().unwrap();
    let Handshake::Welcome(mut session) = sim::dial(
        &url,
        &domain,
        &key(1),
        "Echo machine",
        Some(ca.http1_client()),
    )
    .await
    .unwrap() else {
        panic!("expected Welcome");
    };
    tokio::spawn(async move {
        while let Some(mut stream) = session.streams.recv().await {
            tokio::spawn(async move {
                let mut buf = [0_u8; 4096];
                while let Ok(n @ 1..) = stream.read(&mut buf).await {
                    if stream.write_all(&buf[..n]).await.is_err() {
                        break;
                    }
                    drop(stream.flush().await);
                }
            });
        }
    });
}

#[tokio::test]
async fn webtransport_multiplexes_concurrent_bidi_streams_to_machine() {
    let (ca, tcp_addr, quic_addr, _front, stop, _dir) = start_dual_stack_relay().await;
    connect_echo_machine(&ca, tcp_addr).await;

    let client = ca.h3_client_endpoint();
    let conn = client
        .connect(quic_addr, "localhost")
        .unwrap()
        .await
        .unwrap();
    let path = format!("/v1/sealed/{}", key(1).machine_id());
    let (_sess_send, _sess_recv, session_id) = open_wt_session(&conn, &path).await;

    let (mut s1_tx, mut s1_rx) = open_wt_bidi(&conn, session_id).await;
    let (mut s2_tx, mut s2_rx) = open_wt_bidi(&conn, session_id).await;

    s1_tx
        .write_all(&encode_wt_frame(WT_FRAME_DATA, b"stream-one-sse"))
        .await
        .unwrap();
    s2_tx
        .write_all(&encode_wt_frame(WT_FRAME_DATA, b"stream-two-rpc"))
        .await
        .unwrap();

    assert_eq!(
        read_wt_frame(&mut s1_rx).await,
        (WT_FRAME_DATA, b"stream-one-sse".to_vec())
    );
    assert_eq!(
        read_wt_frame(&mut s2_rx).await,
        (WT_FRAME_DATA, b"stream-two-rpc".to_vec())
    );

    // Ping/pong works natively on the WebTransport stream.
    s1_tx
        .write_all(&encode_wt_frame(WT_FRAME_PING, b"12345678"))
        .await
        .unwrap();
    assert_eq!(
        read_wt_frame(&mut s1_rx).await,
        (WT_FRAME_PONG, b"12345678".to_vec())
    );

    drop(stop);
}

#[tokio::test]
async fn quic_connection_migration_keeps_webtransport_session_alive() {
    let (ca, tcp_addr, quic_addr, _front, stop, _dir) = start_dual_stack_relay().await;
    connect_echo_machine(&ca, tcp_addr).await;

    let client = ca.h3_client_endpoint();
    let conn = client
        .connect(quic_addr, "localhost")
        .unwrap()
        .await
        .unwrap();
    let path = format!("/v1/sealed/{}", key(1).machine_id());
    let (_sess_send, _sess_recv, session_id) = open_wt_session(&conn, &path).await;
    let (mut send, mut recv) = open_wt_bidi(&conn, session_id).await;

    send.write_all(&encode_wt_frame(WT_FRAME_DATA, b"before-migration"))
        .await
        .unwrap();
    assert_eq!(
        read_wt_frame(&mut recv).await,
        (WT_FRAME_DATA, b"before-migration".to_vec())
    );

    // Rebind the client endpoint to a brand-new UDP socket/port to simulate Wi-Fi -> 5G migration.
    let new_socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let new_addr = new_socket.local_addr().unwrap();
    client.rebind(new_socket).unwrap();

    send.write_all(&encode_wt_frame(WT_FRAME_DATA, b"after-migration"))
        .await
        .unwrap();
    assert_eq!(
        read_wt_frame(&mut recv).await,
        (WT_FRAME_DATA, b"after-migration".to_vec())
    );
    assert_ne!(new_addr.port(), 0);

    drop(stop);
}

#[tokio::test]
async fn http3_health_and_fallback_ws_coexist() {
    let (ca, tcp_addr, quic_addr, _front, stop, _dir) = start_dual_stack_relay().await;
    connect_echo_machine(&ca, tcp_addr).await;

    // HTTP/3 GET /health returns 200 {"ok":true}.
    let client = ca.h3_client_endpoint();
    let conn = client
        .connect(quic_addr, "localhost")
        .unwrap()
        .await
        .unwrap();
    let (mut send, mut recv) = conn.open_bi().await.unwrap();
    send.write_all(&encode_h3_headers(&[
        (":method", "GET"),
        (":scheme", "https"),
        (":authority", "localhost"),
        (":path", "/health"),
    ]))
    .await
    .unwrap();
    drop(send.finish());
    let body = recv.read_to_end(4096).await.unwrap();
    assert!(body.windows(11).any(|w| w == br#"{"ok":true}"#));

    // HTTP/3 unknown path returns 404 (QPACK static 27).
    let (mut send404, mut recv404) = conn.open_bi().await.unwrap();
    send404
        .write_all(&encode_h3_headers(&[
            (":method", "GET"),
            (":scheme", "https"),
            (":authority", "localhost"),
            (":path", "/does-not-exist"),
        ]))
        .await
        .unwrap();
    drop(send404.finish());
    let reply404 = recv404.read_to_end(4096).await.unwrap();
    assert!(
        reply404.contains(&(0xc0 | 0x1b)),
        "expected QPACK static :status 404"
    );

    // HTTP/1.1 WebSocket fallback still serves on the TCP listener.
    let url = format!(
        "wss://localhost:{}/v1/sealed/{}",
        tcp_addr.port(),
        key(1).machine_id()
    );
    let ws = sim::open(&url, Some(ca.http1_client())).await;
    assert!(ws.is_ok(), "WebSocket fallback must coexist with HTTP/3");

    drop(stop);
}
