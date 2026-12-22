//! The gateways' interface, in-process: lookups, presence, and the unlinks pushed to them.

use opensecond_identity::{AccountId, MachineId};
use opensecond_relay::directory::{GatewayDirectory as _, MachineStatus, Presence};
use serde_json::json;

use crate::support::{ACCOUNT, Harness, VECTOR_MACHINE, VECTOR_TIME, machine_id, vector_link};

#[tokio::test]
async fn a_gateway_looks_machines_up_in_one_batch() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let linked: MachineId = VECTOR_MACHINE.parse().unwrap();
    let stranger: MachineId = machine_id(9).parse().unwrap();
    let statuses = harness.gateway.lookup(&[stranger, linked]).await.unwrap();
    assert_eq!(
        statuses,
        [
            MachineStatus::NotLinked,
            MachineStatus::Linked {
                account: AccountId::new(ACCOUNT).unwrap()
            }
        ]
    );
    assert_eq!(harness.gateway.lookup(&[]).await.unwrap(), []);
}

#[tokio::test]
async fn presence_shows_in_the_accounts_list() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let id: MachineId = VECTOR_MACHINE.parse().unwrap();
    harness
        .gateway
        .report(
            &id,
            Presence::Up {
                held_by: "box-1".to_owned(),
            },
        )
        .await
        .unwrap();
    harness.clock.set(VECTOR_TIME + 60_000);
    let token = harness.session(ACCOUNT, &json!({}));
    let up = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(
        (up["connected"].clone(), up["lastSeen"].clone()),
        (json!(true), json!(VECTOR_TIME + 60_000))
    );
    harness.gateway.report(&id, Presence::Down).await.unwrap();
    harness.clock.set(VECTOR_TIME + 120_000);
    let token = harness.session(ACCOUNT, &json!({}));
    let down = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(
        (down["connected"].clone(), down["lastSeen"].clone()),
        (json!(false), json!(VECTOR_TIME + 60_000))
    );
}

#[tokio::test]
async fn a_box_that_starts_again_drops_the_uplinks_it_held() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let id: MachineId = VECTOR_MACHINE.parse().unwrap();
    harness
        .gateway
        .report(
            &id,
            Presence::Up {
                held_by: "box-1".to_owned(),
            },
        )
        .await
        .unwrap();
    // Another box starting changes nothing here.
    harness.gateway.started("box-2").await.unwrap();
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(
        harness.list(&token).await.body["machines"][0]["connected"],
        json!(true)
    );
    // The box that held it crashed and starts again.
    harness.clock.set(VECTOR_TIME + 30_000);
    harness.gateway.started("box-1").await.unwrap();
    let token = harness.session(ACCOUNT, &json!({}));
    let machine = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(
        (machine["connected"].clone(), machine["lastSeen"].clone()),
        (json!(false), json!(VECTOR_TIME + 30_000))
    );
}

#[tokio::test]
async fn the_gateways_authoriser_allows_linked_machines_and_hears_their_unlinks() {
    use opensecond_relay::gateway::{Authoriser as _, DirectoryAuthoriser, Verdict};

    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let linked: MachineId = VECTOR_MACHINE.parse().unwrap();
    let authoriser = DirectoryAuthoriser::start(harness.gateway.clone(), "box-1".to_owned()).await;
    let mut revoked = authoriser.revoked();
    assert_eq!(
        authoriser.check(linked).await,
        Verdict::Allowed {
            account: Some(AccountId::new(ACCOUNT).unwrap())
        }
    );
    let stranger: MachineId = machine_id(9).parse().unwrap();
    assert_eq!(authoriser.check(stranger).await, Verdict::Refused);
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.delete(&token, VECTOR_MACHINE).await.status, 204);
    let heard = tokio::time::timeout(std::time::Duration::from_secs(2), revoked.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heard, linked);
    assert_eq!(authoriser.recheck(vec![linked]).await, [linked]);
}

#[tokio::test]
async fn a_gateway_in_another_process_reaches_the_directory_over_its_private_interface() {
    use opensecond_relay::internal::{RemoteDirectory, router};

    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let interface = router(harness.gateway.clone());
    tokio::spawn(async move { axum::serve(listener, interface).await });
    let remote = RemoteDirectory::connect(format!("http://{address}").parse().unwrap()).unwrap();
    let mut unlinked = remote.unlinked();
    let linked: MachineId = VECTOR_MACHINE.parse().unwrap();
    let stranger: MachineId = machine_id(9).parse().unwrap();
    assert_eq!(
        remote.lookup(&[stranger, linked]).await.unwrap(),
        [
            MachineStatus::NotLinked,
            MachineStatus::Linked {
                account: AccountId::new(ACCOUNT).unwrap()
            }
        ]
    );
    remote.started("box-1").await.unwrap();
    remote
        .report(
            &linked,
            Presence::Up {
                held_by: "box-1".to_owned(),
            },
        )
        .await
        .unwrap();
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(
        harness.list(&token).await.body["machines"][0]["connected"],
        json!(true)
    );
    // The unlink stream is dialled in the background: give it a moment to be up.
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.delete(&token, VECTOR_MACHINE).await.status, 204);
    let heard = tokio::time::timeout(std::time::Duration::from_secs(3), unlinked.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heard, linked);
}

#[tokio::test]
async fn multi_gateway_presence_resolves_gateway_url_and_prevents_stale_clobber() {
    use opensecond_relay::directory::RegionalGateway;

    let gateways = vec![
        RegionalGateway::new("us-east", "https://us-east.relay.example").unwrap(),
        RegionalGateway::new("eu-central", "https://eu-central.relay.example/").unwrap(),
    ];
    let harness = Harness::start_with_gateways(gateways).await;

    // Public discovery endpoint requires no auth.
    let discovery: serde_json::Value = harness
        .http
        .get(format!("{}/v1/gateways", harness.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        discovery,
        json!({
            "gateways": [
                { "region": "us-east", "url": "https://us-east.relay.example" },
                { "region": "eu-central", "url": "https://eu-central.relay.example" },
            ]
        })
    );

    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let id: MachineId = VECTOR_MACHINE.parse().unwrap();

    // Offline machine falls back to default relay domain with gatewayUrl/region omitted.
    let offline = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(
        offline["relayUrl"],
        json!(format!("wss://relay.example/v1/sealed/{VECTOR_MACHINE}"))
    );
    assert!(offline.get("gatewayUrl").is_none());
    assert!(offline.get("region").is_none());

    // Machine connects to eu-central gateway.
    harness
        .gateway
        .report(
            &id,
            Presence::Up {
                held_by: "eu-central".to_owned(),
            },
        )
        .await
        .unwrap();
    let eu = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(
        eu["relayUrl"],
        json!(format!(
            "wss://eu-central.relay.example/v1/sealed/{VECTOR_MACHINE}"
        ))
    );
    assert_eq!(eu["gatewayUrl"], json!("https://eu-central.relay.example"));
    assert_eq!(eu["region"], json!("eu-central"));

    // Machine moves to us-east; a stale DownFrom from eu-central must NOT clear us-east.
    harness
        .gateway
        .report(
            &id,
            Presence::Up {
                held_by: "us-east".to_owned(),
            },
        )
        .await
        .unwrap();
    harness
        .gateway
        .report(
            &id,
            Presence::DownFrom {
                held_by: "eu-central".to_owned(),
            },
        )
        .await
        .unwrap();
    let still_us = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(still_us["connected"], json!(true));
    assert_eq!(still_us["region"], json!("us-east"));
    assert_eq!(
        still_us["gatewayUrl"],
        json!("https://us-east.relay.example")
    );

    // DownFrom from the active gateway clears presence and falls back to default relay domain.
    harness
        .gateway
        .report(
            &id,
            Presence::DownFrom {
                held_by: "us-east".to_owned(),
            },
        )
        .await
        .unwrap();
    let gone = harness.list(&token).await.body["machines"][0].clone();
    assert_eq!(gone["connected"], json!(false));
    assert_eq!(
        gone["relayUrl"],
        json!(format!("wss://relay.example/v1/sealed/{VECTOR_MACHINE}"))
    );
    assert!(gone.get("gatewayUrl").is_none());
    assert!(gone.get("region").is_none());
}

#[tokio::test]
async fn default_directory_advertises_empty_gateway_list() {
    let harness = Harness::start().await;
    let discovery: serde_json::Value = harness
        .http
        .get(format!("{}/v1/gateways", harness.base))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(discovery, json!({ "gateways": [] }));
}

#[tokio::test]
async fn remote_gateway_authenticates_with_shared_secret_over_internal_interface() {
    use opensecond_relay::internal::{RemoteDirectory, RemoteOptions, router_with_secret};

    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let interface = router_with_secret(harness.gateway.clone(), Some("top-secret".to_owned()));
    tokio::spawn(async move { axum::serve(listener, interface).await });

    // Unauthenticated call is rejected with 401.
    let status = harness
        .http
        .get(format!("http://{address}/internal/v1/health"))
        .send()
        .await
        .unwrap()
        .status();
    assert_eq!(status, reqwest::StatusCode::UNAUTHORIZED);

    let wrong = RemoteDirectory::connect_with_options(
        format!("http://{address}").parse().unwrap(),
        RemoteOptions {
            secret: Some("wrong-secret".to_owned()),
            ca: None,
        },
    )
    .unwrap();
    let linked: MachineId = VECTOR_MACHINE.parse().unwrap();
    assert!(wrong.lookup(&[linked]).await.is_err());

    let remote = RemoteDirectory::connect_with_options(
        format!("http://{address}").parse().unwrap(),
        RemoteOptions {
            secret: Some("top-secret".to_owned()),
            ca: None,
        },
    )
    .unwrap();
    let mut unlinked = remote.unlinked();
    assert_eq!(
        remote.lookup(&[linked]).await.unwrap(),
        [MachineStatus::Linked {
            account: AccountId::new(ACCOUNT).unwrap()
        }]
    );
    remote.started("eu-central").await.unwrap();
    remote
        .report(
            &linked,
            Presence::Up {
                held_by: "eu-central".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness.list(&token).await.body["machines"][0]["connected"],
        json!(true)
    );
    remote
        .report(
            &linked,
            Presence::DownFrom {
                held_by: "other-region".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness.list(&token).await.body["machines"][0]["connected"],
        json!(true)
    );
    remote
        .report(
            &linked,
            Presence::DownFrom {
                held_by: "eu-central".to_owned(),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        harness.list(&token).await.body["machines"][0]["connected"],
        json!(false)
    );
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    assert_eq!(harness.delete(&token, VECTOR_MACHINE).await.status, 204);
    let heard = tokio::time::timeout(std::time::Duration::from_secs(3), unlinked.recv())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(heard, linked);
}

#[tokio::test]
async fn remote_gateway_connects_over_https_with_custom_ca() {
    use std::sync::Arc;

    use opensecond_relay::internal::{RemoteDirectory, RemoteOptions, router_with_secret};
    use rcgen::generate_simple_self_signed;
    use rustls::pki_types::pem::PemObject as _;
    use rustls::pki_types::{CertificateDer, PrivateKeyDer};
    use tokio_rustls::TlsAcceptor;

    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));
    assert_eq!(harness.link(&token, &vector_link()).await.status, 200);
    let linked: MachineId = VECTOR_MACHINE.parse().unwrap();

    let certified = generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert_pem = certified.cert.pem();
    let key_pem = certified.signing_key.serialize_pem();
    let dir = tempfile::tempdir().unwrap();
    let ca_path = dir.path().join("ca.pem");
    std::fs::write(&ca_path, &cert_pem).unwrap();

    let certs: Vec<CertificateDer<'static>> = CertificateDer::pem_slice_iter(cert_pem.as_bytes())
        .collect::<Result<_, _>>()
        .unwrap();
    let key = PrivateKeyDer::from_pem_slice(key_pem.as_bytes()).unwrap();
    #[expect(
        deprecated,
        reason = "ring stays the workspace TLS provider for static musl and cross-OS builds without CMake/NASM"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let server_tls = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .unwrap();
    let acceptor = TlsAcceptor::from(Arc::new(server_tls));
    let app = router_with_secret(harness.gateway.clone(), Some("tls-secret".to_owned()));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        loop {
            let Ok((tcp, _)) = listener.accept().await else {
                break;
            };
            let acceptor = acceptor.clone();
            let app = app.clone();
            tokio::spawn(async move {
                let Ok(stream) = acceptor.accept(tcp).await else {
                    return;
                };
                let io = hyper_util::rt::TokioIo::new(stream);
                let svc = hyper::service::service_fn(move |req| {
                    let mut app = app.clone();
                    async move { tower::Service::call(&mut app, req).await }
                });
                drop(
                    hyper::server::conn::http1::Builder::new()
                        .serve_connection(io, svc)
                        .await,
                );
            });
        }
    });

    let remote = RemoteDirectory::connect_with_options(
        format!("https://localhost:{port}").parse().unwrap(),
        RemoteOptions {
            secret: Some("tls-secret".to_owned()),
            ca: Some(ca_path),
        },
    )
    .unwrap();
    assert_eq!(
        remote.lookup(&[linked]).await.unwrap(),
        [MachineStatus::Linked {
            account: AccountId::new(ACCOUNT).unwrap()
        }]
    );
    task.abort();
}
