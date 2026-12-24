//! `opensecond-relay serve` as a whole: `--role gateway` with an allow list, and a planned
//! restart that hands the listening socket to a `--takeover` process.

use std::time::Duration;

use clap::Parser as _;
use opensecond_relay::cli::{Cli, Command, ServeArgs};
use opensecond_relay::sim::{self, Handshake};

use crate::support::{DOMAIN, key};

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: uses ring TLS explicitly so reqwest needs no global crypto provider"
)]
fn http_client() -> reqwest::Client {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    reqwest::Client::builder()
        .use_preconfigured_tls(tls)
        .build()
        .unwrap()
}

#[expect(
    clippy::unwrap_used,
    reason = "a test helper: the arguments are the test's own"
)]
fn args(extra: &[&str]) -> ServeArgs {
    let mut all = vec![
        "opensecond-relay",
        "serve",
        "--role",
        "gateway",
        "--domain",
        DOMAIN,
    ];
    all.extend_from_slice(extra);
    let Command::Serve(serve) = Cli::try_parse_from(all).unwrap().command;
    serve
}

#[cfg(unix)]
#[tokio::test]
async fn a_gateway_hands_its_socket_to_the_next_process_without_dropping_machines() {
    let dir = tempfile::tempdir().unwrap();
    let machines = dir.path().join("machines");
    std::fs::write(&machines, format!("{}\n", key(1).machine_id())).unwrap();
    let handover = dir.path().join("handover.sock");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let common = [
        "--machines",
        machines.to_str().unwrap(),
        "--listen",
        &listen,
        "--handover-socket",
        handover.to_str().unwrap(),
    ];
    let old = tokio::spawn(opensecond_relay::serve(
        args(&common),
        std::future::pending(),
    ));
    let url = format!("ws://{listen}/v1/uplink");
    let domain: opensecond_identity::RelayDomain = DOMAIN.parse().unwrap();
    let machine_key = key(1);
    let dial = || sim::dial(&url, &domain, &machine_key, "Main computer", None);
    let mut first = None;
    for _ in 0..50 {
        if let Ok(Handshake::Welcome(machine)) = dial().await {
            first = Some(machine);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut first = first.expect("the old process welcomes the machine");

    let mut takeover = common.to_vec();
    takeover.push("--takeover");
    let new = tokio::spawn(opensecond_relay::serve(
        args(&takeover),
        std::future::pending(),
    ));
    // The old process tells the machine to move.
    let drain = tokio::time::timeout(Duration::from_secs(5), first.control.recv())
        .await
        .unwrap();
    assert!(
        matches!(drain, Some(opensecond_api::relay::Control::Drain(drain)) if drain.within == 10)
    );
    // The machine moves: the same address now reaches the new process.
    let Ok(Handshake::Welcome(_second)) = dial().await else {
        panic!("the new process doesn't welcome the machine")
    };
    first.close().await;
    // With nothing left, the old process stops.
    let stopped = tokio::time::timeout(Duration::from_secs(10), old).await;
    assert!(matches!(stopped, Ok(Ok(Ok(())))), "{stopped:?}");
    assert!(!new.is_finished());
    new.abort();
}

#[tokio::test]
async fn settings_that_dont_fit_the_role_stop_the_start() {
    let refused = opensecond_relay::serve(args(&[]), std::future::pending()).await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("OPENSECOND_RELAY_MACHINES"),
        "a gateway needs an authoriser"
    );
    let public_metrics = args(&["--machines", "/dev/null", "--metrics", "0.0.0.0:9100"]);
    let refused = opensecond_relay::serve(public_metrics, std::future::pending()).await;
    assert!(
        refused
            .unwrap_err()
            .to_string()
            .contains("OPENSECOND_RELAY_METRICS")
    );
}

#[tokio::test]
async fn takeover_with_nothing_to_take_binds_the_socket_itself() {
    let dir = tempfile::tempdir().unwrap();
    let machines = dir.path().join("machines");
    std::fs::write(&machines, format!("{}\n", key(1).machine_id())).unwrap();
    let handover = dir.path().join("handover.sock");
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let first = args(&[
        "--machines",
        machines.to_str().unwrap(),
        "--listen",
        &listen,
        "--handover-socket",
        handover.to_str().unwrap(),
        "--takeover",
    ]);
    let serving = tokio::spawn(opensecond_relay::serve(first, std::future::pending()));
    let domain: opensecond_identity::RelayDomain = DOMAIN.parse().unwrap();
    let url = format!("ws://{listen}/v1/uplink");
    let mut welcomed = false;
    for _ in 0..50 {
        if let Ok(Handshake::Welcome(_)) =
            sim::dial(&url, &domain, &key(1), "Main computer", None).await
        {
            welcomed = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(welcomed);
    serving.abort();
}

#[tokio::test]
async fn gateway_serves_ping_and_health_probes() {
    let dir = tempfile::tempdir().unwrap();
    let machines = dir.path().join("machines");
    std::fs::write(&machines, format!("{}\n", key(1).machine_id())).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let listen = format!("127.0.0.1:{port}");
    let serving = tokio::spawn(opensecond_relay::serve(
        args(&[
            "--machines",
            machines.to_str().unwrap(),
            "--listen",
            &listen,
        ]),
        std::future::pending(),
    ));
    let client = http_client();
    let mut ready = false;
    for _ in 0..50 {
        if let Ok(res) = client.get(format!("http://{listen}/ping")).send().await
            && res.status() == reqwest::StatusCode::OK
        {
            assert_eq!(res.text().await.unwrap(), r#"{"ok":true}"#);
            ready = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(ready, "/ping never answered 200");

    let head = client
        .head(format!("http://{listen}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(head.status(), reqwest::StatusCode::OK);
    let health = client
        .get(format!("http://{listen}/health"))
        .send()
        .await
        .unwrap();
    assert_eq!(health.status(), reqwest::StatusCode::OK);
    assert_eq!(health.text().await.unwrap(), r#"{"ok":true}"#);
    let wrong_method = client
        .post(format!("http://{listen}/ping"))
        .send()
        .await
        .unwrap();
    assert_eq!(
        wrong_method.status(),
        reqwest::StatusCode::METHOD_NOT_ALLOWED
    );
    serving.abort();
}

#[expect(
    clippy::disallowed_methods,
    reason = "test mock JWKS endpoint, not part of the OpenAPI document"
)]
#[expect(clippy::unwrap_used, reason = "test helper")]
async fn spawn_jwks(encoding: &jsonwebtoken::EncodingKey) -> (u16, tokio::task::JoinHandle<()>) {
    use jsonwebtoken::{Algorithm, jwk::Jwk};
    let mut jwk = Jwk::from_encoding_key(encoding, Algorithm::RS256).unwrap();
    jwk.common.key_id = Some("test-kid".to_owned());
    let mut jwk_json = serde_json::to_value(jwk).unwrap();
    jwk_json["use"] = serde_json::json!("sig");
    let jwks_body = serde_json::json!({ "keys": [jwk_json] }).to_string();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let router = axum::Router::new().route(
        "/.well-known/jwks.json",
        axum::routing::get(move || {
            let body = jwks_body.clone();
            async move { ([(http::header::CONTENT_TYPE, "application/json")], body) }
        }),
    );
    let task = tokio::spawn(async move {
        drop(axum::serve(listener, router).await);
    });
    (port, task)
}

async fn wait_ok(client: &reqwest::Client, url: &str) {
    let mut up = false;
    for _ in 0..100 {
        if let Ok(res) = client.get(url).send().await
            && res.status() == reqwest::StatusCode::OK
        {
            up = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(up, "{url} did not become ready");
}

#[expect(clippy::unwrap_used, reason = "test helper")]
fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

#[expect(clippy::unwrap_used, reason = "test helper")]
async fn mint_and_link(
    client: &reqwest::Client,
    dir_port: u16,
    encoding: &jsonwebtoken::EncodingKey,
    domain: &opensecond_identity::RelayDomain,
    machine_key: &opensecond_identity::SecretKey,
) -> String {
    use jsonwebtoken::{Algorithm, Header};
    use opensecond_api::connect::SignedLink;
    use opensecond_identity::{AccountId, MachineName, UnixMillis};

    let now_ms = u64::try_from(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis(),
    )
    .unwrap();
    let now_sec = now_ms / 1_000;
    let mut header = Header::new(Algorithm::RS256);
    header.kid = Some("test-kid".to_owned());
    let token = jsonwebtoken::encode(
        &header,
        &serde_json::json!({
            "aud": "opensecond-directory",
            "exp": now_sec + 120,
            "iat": now_sec,
            "iss": "https://clerk.example",
            "nbf": now_sec - 5,
            "sub": "user_multi_region",
        }),
        encoding,
    )
    .unwrap();
    let link = SignedLink::sign(
        machine_key,
        MachineName::cut("Home").unwrap(),
        AccountId::new("user_multi_region").unwrap(),
        domain.clone(),
        UnixMillis::new(now_ms).unwrap(),
    );
    let linked = client
        .post(format!("http://127.0.0.1:{dir_port}/v1/machines"))
        .bearer_auth(&token)
        .json(&link)
        .send()
        .await
        .unwrap();
    assert_eq!(linked.status(), reqwest::StatusCode::OK);
    token
}

#[expect(clippy::unwrap_used, reason = "test helper")]
async fn wait_for_eu_presence(
    client: &reqwest::Client,
    dir_port: u16,
    eu_port: u16,
    token: &str,
    machine_id: &opensecond_identity::MachineId,
) {
    let mut matched = false;
    for _ in 0..40 {
        let list: serde_json::Value = client
            .get(format!("http://127.0.0.1:{dir_port}/v1/machines"))
            .bearer_auth(token)
            .send()
            .await
            .unwrap()
            .json()
            .await
            .unwrap();
        let entry = &list["machines"][0];
        if entry["connected"] == serde_json::json!(true)
            && entry["region"] == serde_json::json!("eu-central")
            && entry["gatewayUrl"] == serde_json::json!(format!("http://127.0.0.1:{eu_port}"))
            && entry["relayUrl"]
                == serde_json::json!(format!("ws://127.0.0.1:{eu_port}/v1/sealed/{machine_id}"))
        {
            matched = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        matched,
        "directory did not reflect eu-central gateway presence"
    );
}

#[tokio::test]
async fn central_all_node_and_regional_gateway_coordinate_over_internal_interface() {
    use rsa::Generate as _;
    use rsa::pkcs1::EncodeRsaPrivateKey as _;

    let rsa_key = rsa::PrivateKey::generate();
    let der = rsa_key.to_pkcs1_der().unwrap();
    let encoding = jsonwebtoken::EncodingKey::from_rsa_der(der.as_bytes());
    let (jwks_port, jwks_task) = spawn_jwks(&encoding).await;

    let (dir_port, internal_port, eu_port) = (free_port(), free_port(), free_port());
    let tmp = tempfile::tempdir().unwrap();
    let db = tmp.path().join("directory.db");
    let gateways_arg =
        format!("us-east=http://127.0.0.1:{dir_port},eu-central=http://127.0.0.1:{eu_port}");
    let Command::Serve(central_args) = Cli::try_parse_from([
        "opensecond-relay",
        "serve",
        "--role",
        "all",
        "--domain",
        DOMAIN,
        "--box",
        "us-east",
        "--listen",
        &format!("127.0.0.1:{dir_port}"),
        "--internal-listen",
        &format!("127.0.0.1:{internal_port}"),
        "--internal-secret",
        "region-secret",
        "--database",
        db.to_str().unwrap(),
        "--clerk-issuer",
        "https://clerk.example",
        "--clerk-jwks-url",
        &format!("http://127.0.0.1:{jwks_port}/.well-known/jwks.json"),
        "--gateway",
        &gateways_arg,
    ])
    .unwrap()
    .command;
    let central_task = tokio::spawn(opensecond_relay::serve(
        central_args,
        std::future::pending(),
    ));
    let eu_args = args(&[
        "--box",
        "eu-central",
        "--listen",
        &format!("127.0.0.1:{eu_port}"),
        "--directory-internal",
        &format!("http://127.0.0.1:{internal_port}"),
        "--internal-secret",
        "region-secret",
    ]);
    let eu_task = tokio::spawn(opensecond_relay::serve(eu_args, std::future::pending()));

    let client = http_client();
    wait_ok(&client, &format!("http://127.0.0.1:{dir_port}/v1/gateways")).await;
    wait_ok(&client, &format!("http://127.0.0.1:{eu_port}/ping")).await;

    let machine_key = key(1);
    let domain: opensecond_identity::RelayDomain = DOMAIN.parse().unwrap();
    let token = mint_and_link(&client, dir_port, &encoding, &domain, &machine_key).await;

    let mut welcomed = None;
    for _ in 0..50 {
        if let Ok(Handshake::Welcome(m)) = sim::dial(
            &format!("ws://127.0.0.1:{eu_port}/v1/uplink"),
            &domain,
            &machine_key,
            "Home",
            None,
        )
        .await
        {
            welcomed = Some(m);
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let machine = welcomed.expect("EU gateway welcomes machine via remote directory");

    wait_for_eu_presence(
        &client,
        dir_port,
        eu_port,
        &token,
        &machine_key.machine_id(),
    )
    .await;

    machine.close().await;
    eu_task.abort();
    central_task.abort();
    jwks_task.abort();
}
