//! The relay ending TLS itself: ALPN `http/1.1`, the gateway behind it, and a certificate
//! renewed in place.

use std::sync::Arc;
use std::time::Duration;

use opensecond_relay::gateway::{AllowList, Gateway, GatewayConfig, Metrics};
use opensecond_relay::server::{ClientHeader, Front, ProxySettings};
use opensecond_relay::sim::{self, Handshake};
use opensecond_relay::tls::{CertFiles, server_config_polling};
use rcgen::{BasicConstraints, CertificateParams, CertifiedIssuer, IsCa, KeyPair};

use crate::support::{DOMAIN, key, timings};

/// A CA made for the test, which signs certificates for `localhost`.
struct Ca {
    issuer: CertifiedIssuer<'static, KeyPair>,
}

#[expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure fails the test that called them"
)]
impl Ca {
    fn new() -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).unwrap();
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        let issuer = CertifiedIssuer::self_signed(params, KeyPair::generate().unwrap()).unwrap();
        Self { issuer }
    }

    /// A certificate and key for `localhost`, as PEM.
    fn leaf(&self) -> (String, String) {
        let key = KeyPair::generate().unwrap();
        let params = CertificateParams::new(vec!["localhost".to_owned()]).unwrap();
        let cert = params.signed_by(&key, &self.issuer).unwrap();
        (cert.pem(), key.serialize_pem())
    }

    fn client(&self) -> Arc<rustls::ClientConfig> {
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

#[tokio::test]
async fn machines_connect_over_tls_and_a_renewed_certificate_is_picked_up() {
    let dir = tempfile::tempdir().unwrap();
    let files = CertFiles {
        cert: dir.path().join("cert.pem"),
        key: dir.path().join("key.pem"),
    };
    let first = Ca::new();
    let (cert, cert_key) = first.leaf();
    std::fs::write(&files.cert, cert).unwrap();
    std::fs::write(&files.key, cert_key).unwrap();
    let allow_list = dir.path().join("machines");
    std::fs::write(&allow_list, format!("{}\n", key(1).machine_id())).unwrap();

    let metrics = Arc::new(Metrics::default());
    let tls = server_config_polling(
        files.clone(),
        Arc::clone(&metrics),
        Duration::from_millis(100),
    )
    .unwrap();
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
        metrics: Arc::clone(&metrics),
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(opensecond_relay::server::serve(
        listener,
        Some(tls),
        front,
        std::future::pending(),
    ));
    let url = format!("wss://localhost:{port}/v1/uplink");
    let dial = |client| {
        let url = url.clone();
        async move {
            sim::dial(
                &url,
                &DOMAIN.parse().unwrap(),
                &key(1),
                "Main computer",
                Some(client),
            )
            .await
        }
    };
    assert!(matches!(
        dial(first.client()).await,
        Ok(Handshake::Welcome(_))
    ));

    // The certificate is renewed, by another CA: new connections get the new one.
    let second = Ca::new();
    let (cert, cert_key) = second.leaf();
    std::fs::write(&files.key, cert_key).unwrap();
    std::fs::write(&files.cert, cert).unwrap();
    let mut renewed = false;
    for _ in 0..50 {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if matches!(dial(second.client()).await, Ok(Handshake::Welcome(_))) {
            renewed = true;
            break;
        }
    }
    assert!(renewed, "the renewed certificate was never served");
    assert!(
        dial(first.client()).await.is_err(),
        "the old certificate is gone"
    );
}
