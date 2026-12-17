//! A device of the machine's own account pairing with no code
//! (`POST /api/auth/pair/sealed/account`): a stand-in account directory answers for each token.
//! A client (no runner) is taken when the machine is a Home of the token's account, and is never
//! listed itself; a computer that joins with its runner is taken only when the session's device
//! is also a Device that joined this Home.

#![expect(
    clippy::unwrap_used,
    reason = "the stand-in directory and the runner's side run in helpers: a failure fails the test"
)]

use std::sync::Arc;

use axum::Router;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use opensecond_api::sealed::{AccountJoinAnswer, PAIR_ACCOUNT};
use opensecond_identity::{MachineId, SecretKey};
use opensecond_server::sealed::SealedPeer;
use opensecond_server::services::account_directory::AccountDirectory;
use opensecond_server::services::runner_pairing::KnownRunner;
use serde_json::{Value, json};
use tokio::net::TcpListener;

use crate::common::{Answer, Call, MACHINE_SEED, TestApp};

/// The machine's id: [`MACHINE_SEED`]'s.
fn home() -> MachineId {
    SecretKey::from_bytes(&MACHINE_SEED).machine_id()
}

/// A listed machine.
fn listed(key: &SecretKey, role: &str, home: Option<MachineId>) -> Value {
    let id = key.machine_id();
    let mut machine = json!({
        "id": id.to_string(),
        "publicKey": key.public_key().to_string(),
        "name": "Machine",
        "relayUrl": format!("wss://relay.example/v1/sealed/{id}"),
        "connected": false,
        "lastSeen": null,
        "linkedAt": 1_795_000_000_000_u64,
        "role": role,
    });
    if let Some(home) = home {
        machine["homeMachineId"] = json!(home.to_string());
    }
    machine
}

/// A stand-in directory on loopback: `Bearer <token>` lists `accounts[token]`, any other token
/// is refused with 401, and `Bearer down` with 503.
#[expect(
    clippy::disallowed_methods,
    reason = "a stand-in for the relay's directory, which isn't in the server's document"
)]
async fn directory(accounts: Vec<(&'static str, Vec<Value>)>) -> AccountDirectory {
    let accounts = Arc::new(accounts);
    let app = Router::new().route(
        "/v1/machines",
        get(move |headers: HeaderMap| {
            let accounts = Arc::clone(&accounts);
            async move {
                let token = headers
                    .get("authorization")
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.strip_prefix("Bearer "))
                    .unwrap_or_default()
                    .to_owned();
                if token == "down" {
                    return (StatusCode::SERVICE_UNAVAILABLE, axum::Json(json!({})));
                }
                match accounts.iter().find(|(known, _)| *known == token) {
                    Some((_, machines)) => {
                        (StatusCode::OK, axum::Json(json!({ "machines": machines })))
                    }
                    None => (
                        StatusCode::UNAUTHORIZED,
                        axum::Json(json!({"error": "Sign in.", "code": "sign-in", "signIn": true})),
                    ),
                }
            }
        }),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    AccountDirectory::at(format!("http://127.0.0.1:{port}").parse().unwrap()).unwrap()
}

fn join(token: &str, runner: bool) -> Value {
    let mut body = json!({
        "accountToken": token, "name": "Laptop", "model": "linux"
    });
    if runner {
        body["runner"] = json!({"name": "laptop", "platform": "linux", "version": "0.1.0"});
    }
    body
}

async fn ask(app: &TestApp, peer: &SealedPeer, body: &Value) -> Answer {
    let mut request = Call::post(PAIR_ACCOUNT).json(body).request();
    request.extensions_mut().insert(peer.clone());
    Answer::read(app.send(request).await).await
}

fn peer_of(device: &SecretKey) -> SealedPeer {
    SealedPeer::detached(device.public_key(), [3; 32])
}

#[tokio::test]
pub(crate) async fn a_device_of_this_home_joins_with_its_runner_and_no_code() {
    let app = TestApp::with_machine().await;
    let device = SecretKey::generate().unwrap();
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    app.state.sealed().use_account_directory(
        directory(vec![(
            "good",
            vec![
                listed(&machine, "home", None),
                listed(&device, "device", Some(home())),
            ],
        )])
        .await,
    );
    let peer = peer_of(&device);
    let answer = ask(&app, &peer, &join("good", true)).await;
    assert_eq!(answer.status.as_u16(), 200, "{}", answer.json());
    let joined: AccountJoinAnswer = answer.read_as();
    assert!(joined.device.ok);
    assert!(joined.device.access.is_some());
    assert_eq!(
        joined.device.machine.unwrap().public_key(),
        &machine.public_key()
    );
    let runner = joined.runner.unwrap();
    assert_eq!(runner.name, "laptop");
    assert_ne!(runner.token, "");
    // The session's key is on the new row, and the session is now that row's.
    let row = app
        .state
        .sealed()
        .keys()
        .find(device.public_key().as_bytes(), app.clock_now())
        .await
        .unwrap();
    assert_eq!(
        row.map(opensecond_core::DeviceId::get),
        joined.device.device.map(opensecond_api::ids::DeviceId::get)
    );
    assert_eq!(peer.row(), row);
    // The runner is paired, dialling out only.
    let paired = app.state.runner_pairing().list();
    assert!(
        paired.iter().any(|known| matches!(
            known,
            KnownRunner::Paired(runner) if runner.pairing.name == "laptop" && runner.pairing.url.is_empty()
        )),
        "{paired:?}"
    );
}

#[tokio::test]
pub(crate) async fn a_join_is_refused_unless_the_directory_vouches_for_both() {
    let app = TestApp::with_machine().await;
    let device = SecretKey::generate().unwrap();
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    let other_home = SecretKey::generate().unwrap();
    app.state.sealed().use_account_directory(
        directory(vec![
            // Another account: this machine isn't there.
            (
                "other",
                vec![
                    listed(&other_home, "home", None),
                    listed(&device, "device", Some(other_home.machine_id())),
                ],
            ),
            // This account, but the device joined another Home.
            (
                "elsewhere",
                vec![
                    listed(&machine, "home", None),
                    listed(&other_home, "home", None),
                    listed(&device, "device", Some(other_home.machine_id())),
                ],
            ),
            // This account, the machine a Device itself.
            (
                "device",
                vec![
                    listed(&machine, "device", Some(other_home.machine_id())),
                    listed(&other_home, "home", None),
                    listed(&device, "device", Some(home())),
                ],
            ),
        ])
        .await,
    );
    for (token, status) in [
        ("other", 403),
        ("elsewhere", 403),
        ("device", 403),
        ("expired", 401),
        ("down", 503),
    ] {
        let peer = peer_of(&device);
        let answer = ask(&app, &peer, &join(token, true)).await;
        assert_eq!(answer.status.as_u16(), status, "{token}: {}", answer.json());
        assert_eq!(peer.row(), None, "{token}");
    }
    // Nothing was paired.
    assert!(
        app.state
            .sealed()
            .keys()
            .find(device.public_key().as_bytes(), app.clock_now())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !app.state
            .runner_pairing()
            .list()
            .iter()
            .any(|known| matches!(known, KnownRunner::Paired(_)))
    );
}

#[tokio::test]
pub(crate) async fn a_join_needs_a_directory_a_pairing_session_and_one_try() {
    let app = TestApp::with_machine().await;
    let device = SecretKey::generate().unwrap();
    // No directory: a machine not reached through an account's relay.
    let answer = ask(&app, &peer_of(&device), &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 404, "{}", answer.json());
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    app.state.sealed().use_account_directory(
        directory(vec![(
            "good",
            vec![
                listed(&machine, "home", None),
                listed(&device, "device", Some(home())),
            ],
        )])
        .await,
    );
    // Not in a sealed session at all.
    let answer = Answer::read(
        app.send(
            Call::post(PAIR_ACCOUNT)
                .json(&join("good", false))
                .request(),
        )
        .await,
    )
    .await;
    assert_eq!(answer.status.as_u16(), 401);
    // A body that isn't a join, then a second try in the same session.
    let peer = peer_of(&device);
    let answer = ask(&app, &peer, &json!({"name": "Laptop"})).await;
    assert_eq!(answer.status.as_u16(), 400);
    let answer = ask(&app, &peer, &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 400);
    // A fresh session joins, without a runner.
    let answer = ask(&app, &peer_of(&device), &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 200, "{}", answer.json());
    let joined: AccountJoinAnswer = answer.read_as();
    assert!(joined.runner.is_none());
}

/// A client (a phone, or a desktop app's chats) pairs on the account alone: the directory lists
/// this machine as a Home and nothing for the client, which takes no machine place there.
#[tokio::test]
pub(crate) async fn a_client_of_the_account_pairs_with_no_code_and_no_place_in_the_directory() {
    let app = TestApp::with_machine().await;
    let client = SecretKey::generate().unwrap();
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    let other_home = SecretKey::generate().unwrap();
    app.state.sealed().use_account_directory(
        directory(vec![(
            "good",
            vec![
                listed(&machine, "home", None),
                listed(&other_home, "home", None),
            ],
        )])
        .await,
    );
    // No code outstanding: the account is enough.
    assert!(!app.state.pairing().has_outstanding().await.unwrap());
    let peer = peer_of(&client);
    let answer = ask(&app, &peer, &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 200, "{}", answer.json());
    let joined: AccountJoinAnswer = answer.read_as();
    assert!(joined.device.ok);
    assert!(joined.device.access.is_some());
    assert!(joined.device.refresh.is_some());
    assert!(joined.runner.is_none());
    let identity = joined.device.machine.unwrap();
    assert_eq!(identity.public_key(), &machine.public_key());
    assert_eq!(identity.id(), &home());
    // The session's key is on the new row, and the session is now that row's.
    let row = app
        .state
        .sealed()
        .keys()
        .find(client.public_key().as_bytes(), app.clock_now())
        .await
        .unwrap();
    assert!(row.is_some());
    assert_eq!(
        row.map(opensecond_core::DeviceId::get),
        joined.device.device.map(opensecond_api::ids::DeviceId::get)
    );
    assert_eq!(peer.row(), row);
    // No runner was paired for it.
    assert!(
        !app.state
            .runner_pairing()
            .list()
            .iter()
            .any(|known| matches!(known, KnownRunner::Paired(_)))
    );
    // The same session can't pair twice.
    let again = ask(&app, &peer, &join("good", false)).await;
    assert_eq!(again.status.as_u16(), 401, "{}", again.json());
}

/// A client is refused when the token's account doesn't have this machine as a Home, when the
/// directory refuses the token, and when the directory can't answer; nothing is paired.
#[tokio::test]
pub(crate) async fn a_client_is_refused_unless_this_machine_is_a_home_of_the_account() {
    let app = TestApp::with_machine().await;
    let client = SecretKey::generate().unwrap();
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    let other_home = SecretKey::generate().unwrap();
    app.state.sealed().use_account_directory(
        directory(vec![
            // Another account: this machine isn't there.
            ("other", vec![listed(&other_home, "home", None)]),
            // This account, the machine a Device of another Home.
            (
                "device",
                vec![
                    listed(&other_home, "home", None),
                    listed(&machine, "device", Some(other_home.machine_id())),
                ],
            ),
            // An account with nothing linked.
            ("empty", vec![]),
        ])
        .await,
    );
    for (token, status, words) in [
        ("other", 403, "another account"),
        ("device", 403, "another account"),
        ("empty", 403, "another account"),
        ("expired", 401, "Sign in again"),
        ("down", 503, "Try again"),
    ] {
        let peer = peer_of(&client);
        let answer = ask(&app, &peer, &join(token, false)).await;
        assert_eq!(answer.status.as_u16(), status, "{token}: {}", answer.json());
        let error = answer.json()["error"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        assert!(error.contains(words), "{token}: {error}");
        assert_eq!(peer.row(), None, "{token}");
    }
    assert!(
        app.state
            .sealed()
            .keys()
            .find(client.public_key().as_bytes(), app.clock_now())
            .await
            .unwrap()
            .is_none()
    );
}

/// A directory that can't be reached at all is a 503, and nothing is paired.
#[tokio::test]
pub(crate) async fn a_client_is_told_to_retry_when_the_directory_is_unreachable() {
    let app = TestApp::with_machine().await;
    let client = SecretKey::generate().unwrap();
    // A loopback port nothing listens on.
    let port = {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        listener.local_addr().unwrap().port()
    };
    app.state.sealed().use_account_directory(
        AccountDirectory::at(format!("http://127.0.0.1:{port}").parse().unwrap()).unwrap(),
    );
    let peer = peer_of(&client);
    let answer = ask(&app, &peer, &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 503, "{}", answer.json());
    assert_eq!(peer.row(), None);
}

/// A computer that brings its runner still needs to be linked as a Device of this Home: the
/// account alone, enough for a client, doesn't let a runner in.
#[tokio::test]
pub(crate) async fn a_runner_join_still_needs_the_computer_linked_as_a_device() {
    let app = TestApp::with_machine().await;
    let computer = SecretKey::generate().unwrap();
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    app.state.sealed().use_account_directory(
        directory(vec![("good", vec![listed(&machine, "home", None)])]).await,
    );
    let peer = peer_of(&computer);
    let answer = ask(&app, &peer, &join("good", true)).await;
    assert_eq!(answer.status.as_u16(), 403, "{}", answer.json());
    let error = answer.json()["error"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(error.contains("as a Device of this Home"), "{error}");
    assert_eq!(peer.row(), None);
    assert!(
        !app.state
            .runner_pairing()
            .list()
            .iter()
            .any(|known| matches!(known, KnownRunner::Paired(_)))
    );
    // The same computer, as a client with no runner, pairs.
    let answer = ask(&app, &peer_of(&computer), &join("good", false)).await;
    assert_eq!(answer.status.as_u16(), 200, "{}", answer.json());
    let joined: AccountJoinAnswer = answer.read_as();
    assert!(joined.runner.is_none());
}

/// The real client, end to end, as a phone on an account-linked Home with no code outstanding:
/// the Home takes the pairing session, the client pairs with its account token, and is served as
/// a paired device through the relay.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_client_pairs_with_its_account_through_the_relay_with_no_code_outstanding() {
    use opensecond_api::sealed::AccountJoin;
    use opensecond_client::transport::http::{HeaderValue, Method, header};
    use opensecond_client::transport::sealed::{MemoryTickets, SealedConfig, StaticKey};
    use opensecond_client::transport::{RelayDial, Request, Sealed, Timeouts, Transport};
    use opensecond_identity::{Role, UnixMillis};

    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    app.state.sealed().use_account_directory(
        directory(vec![("good", vec![listed(&machine, "home", None)])]).await,
    );
    assert!(!app.state.pairing().has_outstanding().await.unwrap());
    let relay = crate::sealed::Relay::start().await;
    let tasks = opensecond_server::sealed::start(
        &app.state,
        &relay.url(),
        None,
        crate::common::REQUEST_TIMEOUT,
    )
    .unwrap();
    let route = relay.route(&machine);
    let pinned = machine.public_key();
    let (joined, status) = tokio::task::spawn_blocking(move || {
        let identity = SecretKey::generate().unwrap();
        let now = UnixMillis::try_from(std::time::SystemTime::now()).unwrap();
        let tickets = Arc::new(MemoryTickets::new());
        let static_key = StaticKey::generate(&identity, Role::Device, now).unwrap();
        let pairing = Sealed::open(
            RelayDial::plaintext_loopback(&route).unwrap(),
            SealedConfig::pairing(static_key).with_pinned(pinned),
            tickets,
        )
        .unwrap();
        let join = AccountJoin {
            account_token: "good".to_owned(),
            install: None,
            name: "Phone".to_owned(),
            model: "ios".to_owned(),
            platform: None,
            runner: None,
        };
        let joined = pairing.join_account(&join, Timeouts::default()).unwrap();
        let access = joined.device.access.clone().unwrap();
        // The session is now the device's own: a call with its token is answered in it.
        let bearer = HeaderValue::from_str(&format!("Bearer {}", access.expose_secret())).unwrap();
        let request = Request::new(Method::GET, "/api/auth/status".parse().unwrap())
            .with_header(header::AUTHORIZATION, bearer);
        let answer = pairing.send(request, Timeouts::default()).unwrap();
        (joined, answer.status().as_u16())
    })
    .await
    .unwrap();
    assert!(joined.runner.is_none());
    assert!(
        joined.device.ticket.is_some(),
        "a relay ticket comes with it"
    );
    assert_eq!(status, 200, "the paired client is served in its session");
    for task in tasks {
        task.abort();
    }
}

/// The runner, end to end: this computer is linked as a Device of the Home, the runner joins
/// through the (fake) relay with no code, and then reaches the Home through its tunnel: a call
/// with its token is answered, and its own connection (a WebSocket) is taken.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[expect(
    clippy::too_many_lines,
    reason = "one journey, from the join to the runner's connection"
)]
async fn a_runner_joins_through_the_relay_and_reaches_its_home_through_the_tunnel() {
    use opensecond_runner::relay::{JoinAsk, RelayRoute, Tunnel, join};
    use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;

    let app = TestApp::with_machine().await;
    let machine = SecretKey::from_bytes(&MACHINE_SEED);
    let device = SecretKey::generate().unwrap();
    let folder = tempfile::tempdir().unwrap();
    let key_file = folder.path().join("machine.key");
    std::fs::write(&key_file, *device.to_bytes()).unwrap();
    app.state.sealed().use_account_directory(
        directory(vec![(
            "good",
            vec![
                listed(&machine, "home", None),
                listed(&device, "device", Some(home())),
            ],
        )])
        .await,
    );
    let relay = crate::sealed::Relay::start().await;
    let tasks = opensecond_server::sealed::start(
        &app.state,
        &relay.url(),
        None,
        crate::common::REQUEST_TIMEOUT,
    )
    .unwrap();
    let route = RelayRoute::new(
        &relay.route(&machine),
        &machine.public_key().to_string(),
        key_file,
    )
    .unwrap();

    // Another account's token is refused, in the Home's words.
    let refused = {
        let route = route.clone();
        tokio::task::spawn_blocking(move || {
            join(
                &route,
                &JoinAsk {
                    account_token: "expired".to_owned(),
                    device_name: "Laptop".to_owned(),
                    runner_name: "laptop".to_owned(),
                    place: None,
                },
            )
        })
        .await
        .unwrap()
    };
    let refused = refused.unwrap_err().0;
    assert!(
        refused.contains("Sign in again"),
        "the Home's sentence comes back: {refused}"
    );

    let joined = {
        let route = route.clone();
        tokio::task::spawn_blocking(move || {
            join(
                &route,
                &JoinAsk {
                    account_token: "good".to_owned(),
                    device_name: "Laptop".to_owned(),
                    runner_name: "laptop".to_owned(),
                    place: Some("Desk".to_owned()),
                },
            )
        })
        .await
        .unwrap()
        .unwrap()
    };
    assert_eq!(joined.name, "laptop");

    let tunnel = Tunnel::start(route).unwrap();
    let server = tunnel.server();
    // A call with the runner's token, through a device session.
    let mcp = {
        let server = server.clone();
        let token = joined.token.clone();
        tokio::task::spawn_blocking(move || {
            let mut stream =
                std::net::TcpStream::connect(server.trim_start_matches("http://")).unwrap();
            std::io::Write::write_all(
                &mut stream,
                format!(
                    "GET /api/runner/mcp HTTP/1.1\r\nHost: home\r\nAuthorization: Bearer {token}\r\nConnection: close\r\n\r\n"
                )
                .as_bytes(),
            )
            .unwrap();
            let mut answer = String::new();
            std::io::Read::read_to_string(&mut stream, &mut answer).unwrap();
            answer
        })
        .await
        .unwrap()
    };
    assert!(mcp.starts_with("HTTP/1.1 200"), "{mcp}");
    assert!(mcp.contains("mcpServers"), "{mcp}");

    // The runner's own connection, upgraded through the same tunnel.
    let mut request = format!("{}/api/runner/connect", server.replace("http://", "ws://"))
        .into_client_request()
        .unwrap();
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {}", joined.token).parse().unwrap(),
    );
    let (socket, answer) = tokio::time::timeout(
        std::time::Duration::from_secs(20),
        tokio_tungstenite::connect_async(request),
    )
    .await
    .expect("the upgrade is answered")
    .unwrap();
    assert_eq!(answer.status().as_u16(), 101);
    // The Home knows the runner as connected.
    let mut connected = false;
    for _ in 0..100 {
        if app.state.runner_links().is_connected("laptop") {
            connected = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(connected, "the Home holds the runner's connection");
    drop(socket);
    for task in tasks {
        task.abort();
    }
}
