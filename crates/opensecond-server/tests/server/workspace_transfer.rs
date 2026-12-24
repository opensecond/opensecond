//! Integration tests for sealed workspace export/restore, atomic rollback, transfer ticket TTL
//! & replay protection, streaming SSE migration phases, live relay primary promotion/demotion,
//! and `--join-primary` server startup.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert explicit HTTP status codes, payloads, and filesystem state"
)]

use std::collections::HashSet;
use std::fs;
use std::net::SocketAddr;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use http_body_util::BodyExt as _;
use opensecond_api::connect::SignedLink;
use opensecond_api::directory::{MachineList, MachineRole, PrimaryHandoverRecord};
use opensecond_api::paths;
use opensecond_api::workspace::{
    HandoverAction, MigrationPhase, RESTORE_MACHINE_KEY_HEADER, StartMigrationRequest,
    TRANSFER_KEY_HEADER, TransferCodeRequest, TransferCodeResponse, WORKSPACE_MIGRATION_EVENT,
    WorkspaceExportRequest, WorkspaceHandoverRequest, WorkspaceHandoverResponse,
    WorkspaceMigrationEvent, WorkspaceMigrationJob, WorkspaceRestoreResponse,
};
use opensecond_core::OsRandom;
use opensecond_core::session::Session;
use opensecond_core::workspace_transfer::{
    encode_token_b64, hex_lower, manifest_digest, parse_transfer_code,
};
use opensecond_db::{
    Database, DatabaseUrl, MACHINE_ID, PRIMARY_MACHINE_ID, WORKSPACE_ROLE, verify_sqlite_integrity,
};
use opensecond_identity::{
    AccountId, KeyHandoverStatement, MachineName, RelayDomain, Role, SecretKey, UnixMillis,
};
use opensecond_relay::directory::{
    AccountRefusal, AccountVerifier, Clock as RelayClock, Directory, DirectoryConfig, RequestLimits,
};
use opensecond_server::app::Dependencies;
use opensecond_server::config::{AuthMode, Cli, Command as ServerCommand};
use opensecond_server::identity::{self, Machine};
use opensecond_server::services::workspace_transfer::crypto::EncryptingWriter;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

use crate::common::{
    Answer, Call, REQUEST_TIMEOUT, TestApp, check_against_document, documented_path, http_client,
};

const RELAY_DOMAIN: &str = "relay.example";
const TEST_ACCOUNT: &str = "user_workspace_account";

fn current_epoch_ms() -> u64 {
    u64::try_from(jiff::Timestamp::now().as_millisecond()).unwrap()
}

fn body<T: Serialize>(value: &T) -> Value {
    serde_json::to_value(value).unwrap()
}

struct FixedAccountVerifier;

impl AccountVerifier for FixedAccountVerifier {
    fn verify(
        &self,
        _token: &str,
    ) -> impl Future<Output = Result<AccountId, AccountRefusal>> + Send {
        std::future::ready(AccountId::new(TEST_ACCOUNT).map_err(|_| AccountRefusal::SignIn))
    }
}

#[derive(Debug)]
struct FixedRelayClock(AtomicU64);

impl RelayClock for FixedRelayClock {
    fn now(&self) -> UnixMillis {
        UnixMillis::new(self.0.load(Ordering::Relaxed)).unwrap()
    }
}

struct RunningServer {
    base_url: String,
    stop: Option<oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl RunningServer {
    async fn shutdown(mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
        if let Some(task) = self.task.take() {
            drop(task.await);
        }
    }
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.send(()).ok();
        }
    }
}

async fn spawn_server_tcp(app: &TestApp) -> RunningServer {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let state = app.state.clone();
    let (stop, stopped) = oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        drop(
            opensecond_server::run(
                listener,
                state,
                REQUEST_TIMEOUT,
                opensecond_server::Stopping {
                    drain: Duration::from_secs(2),
                    grace: Duration::from_secs(2),
                },
                async {
                    drop(stopped.await);
                },
            )
            .await,
        );
    });
    RunningServer {
        base_url: format!("http://{addr}"),
        stop: Some(stop),
        task: Some(task),
    }
}

async fn spawn_relay_directory(
    root: &Path,
) -> (SocketAddr, String, Directory<FixedAccountVerifier>) {
    let verifier = FixedAccountVerifier;
    let clock = Arc::new(FixedRelayClock(AtomicU64::new(current_epoch_ms())));
    let dir_cfg = DirectoryConfig {
        relay_domain: RELAY_DOMAIN.parse().unwrap(),
        database: root.join("directory.db"),
        account_cap: NonZeroU32::new(8).unwrap(),
        limits: RequestLimits::default(),
        gateways: Vec::new(),
    };
    let directory = Directory::open(dir_cfg, verifier, clock).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let router = directory.router();
    tokio::spawn(async move {
        axum::serve(listener, router).await.unwrap();
    });
    (addr, format!("http://{addr}"), directory)
}

async fn app_with_key(
    seed: u8,
    name: &str,
    directory_url: Option<String>,
    relay_domain: Option<RelayDomain>,
) -> TestApp {
    let machine = Machine::new(
        SecretKey::from_bytes(&[seed; 32]),
        MachineName::cut(name).unwrap(),
    );
    TestApp::with_dependencies(AuthMode::Enforce, |deps, _| Dependencies {
        machine: Some(Arc::new(machine)),
        directory_url,
        relay_domain,
        ..deps
    })
    .await
}

fn seed_workspace_files(app: &TestApp) {
    let data_dir = app.dir();
    fs::create_dir_all(data_dir.join("uploads")).unwrap();
    fs::create_dir_all(data_dir.join("files")).unwrap();
    fs::create_dir_all(data_dir.join("context")).unwrap();
    fs::write(
        data_dir.join("uploads/brief.txt"),
        b"SENSITIVE_UPLOAD_MARKER",
    )
    .unwrap();
    fs::write(data_dir.join("files/ledger.csv"), b"id,value\n1,open\n").unwrap();
    fs::write(data_dir.join("context/notes.md"), b"# Context Memory\n").unwrap();

    let secrets_dir = app.state.secret_links().secrets_dir();
    fs::create_dir_all(secrets_dir).unwrap();
    fs::write(
        secrets_dir.join("connections-vault-key"),
        b"VAULT_SECRET_KEY_BYTES_01234567",
    )
    .unwrap();
    fs::write(
        secrets_dir.join("provider-token"),
        b"SECRET_PROVIDER_CREDENTIAL",
    )
    .unwrap();
}

async fn post_restore_bytes(
    app: &TestApp,
    bearer: Option<&str>,
    transfer_key_header: Option<&str>,
    restore_machine_key: bool,
    payload: Vec<u8>,
) -> Answer {
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(paths::WORKSPACE_RESTORE)
        .header("content-type", "application/octet-stream");
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    if let Some(key) = transfer_key_header {
        builder = builder.header(TRANSFER_KEY_HEADER, key);
    }
    if restore_machine_key {
        builder = builder.header(RESTORE_MACHINE_KEY_HEADER, "true");
    }
    let req = builder.body(Body::from(payload)).unwrap();
    let answer = Answer::read(app.send(req).await).await;
    check_against_document(
        &Method::POST,
        &documented_path(paths::WORKSPACE_RESTORE),
        &answer,
    );
    answer
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|win| win == needle)
}

async fn verify_restored_workspace_state(target: &TestApp) {
    // Verify DATA_ENTRIES, secrets, and SQLite settings all match source.
    assert_eq!(
        fs::read(target.dir().join("uploads/brief.txt")).unwrap(),
        b"SENSITIVE_UPLOAD_MARKER"
    );
    assert_eq!(
        fs::read(target.dir().join("files/ledger.csv")).unwrap(),
        b"id,value\n1,open\n"
    );
    assert_eq!(
        fs::read(target.dir().join("context/notes.md")).unwrap(),
        b"# Context Memory\n"
    );
    let target_secrets = target.state.secret_links().secrets_dir();
    assert_eq!(
        fs::read(target_secrets.join("connections-vault-key")).unwrap(),
        b"VAULT_SECRET_KEY_BYTES_01234567"
    );
    assert_eq!(
        fs::read(target_secrets.join("provider-token")).unwrap(),
        b"SECRET_PROVIDER_CREDENTIAL"
    );

    let restored_db = target.dir().join("opensecond.db");
    verify_sqlite_integrity(&restored_db).await.unwrap();
    let check_db = Database::connect(&DatabaseUrl::from_path(&restored_db).unwrap())
        .await
        .unwrap();
    assert_eq!(
        check_db
            .settings()
            .get(&WORKSPACE_ROLE)
            .await
            .unwrap()
            .as_deref(),
        Some("primary")
    );
    assert_eq!(
        check_db
            .settings()
            .get(&MACHINE_ID)
            .await
            .unwrap()
            .as_deref(),
        Some(
            SecretKey::from_bytes(&[22_u8; 32])
                .machine_id()
                .to_string()
                .as_str()
        )
    );
    check_db.close().await.unwrap();
}

async fn verify_backup_endpoint_unchanged(source: &TestApp, session: &Session) {
    let backup = source.call(Call::get(paths::BACKUP).token(session)).await;
    assert_eq!(backup.status, 200);
    assert_eq!(backup.header("content-type"), "application/gzip");
    let mut tar = tar::Archive::new(GzDecoder::new(backup.bytes.as_slice()));
    let names: Vec<String> = tar
        .entries()
        .unwrap()
        .map(|entry| entry.unwrap().path().unwrap().display().to_string())
        .collect();
    assert!(names.contains(&"opensecond.db".to_owned()), "{names:?}");
}

async fn assert_export_auth_and_bad_requests(source: &TestApp, transfer_key: &[u8; 32]) {
    assert_eq!(
        source
            .call(Call::post(paths::WORKSPACE_EXPORT).json(&json!({})))
            .await
            .status,
        400
    );
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                    redeem_token: Some(encode_token_b64(&[0xaa_u8; 32])),
                    code: None,
                    transfer_key: None,
                    include_machine_key: None,
                })),
            )
            .await
            .status,
        401
    );
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                    redeem_token: None,
                    code: None,
                    transfer_key: Some(encode_token_b64(transfer_key)),
                    include_machine_key: None,
                })),
            )
            .await
            .status,
        401
    );
}

async fn mint_and_export_sealed_bundle(source: &TestApp, session: &Session) -> ([u8; 32], Vec<u8>) {
    // 1. Transfer code validation: 401 unsigned, 400 invalid TTL, 200 valid.
    assert_eq!(
        source
            .call(Call::post(paths::WORKSPACE_TRANSFER_CODE).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_TRANSFER_CODE)
                    .token(session)
                    .json(&json!({ "ttlSeconds": 5 })),
            )
            .await
            .status,
        400
    );
    let ticket: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(session)
                .json(&body(&TransferCodeRequest {
                    ttl_seconds: Some(600),
                    include_machine_key: Some(false),
                    source_url: None,
                })),
        )
        .await
        .read_as();
    assert!(ticket.code.starts_with("oswt_"));
    let derived = parse_transfer_code(&ticket.code).unwrap();
    assert_eq!(ticket.fingerprint, derived.fingerprint);

    // 2. Export validation: 400 empty req, 401 invalid token / unsigned key, 200 redeem, 409 replay.
    assert_export_auth_and_bad_requests(source, &derived.transfer_key).await;

    let redeem_b64 = encode_token_b64(&derived.redeem_token);
    let export_ans = source
        .call(
            Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                redeem_token: Some(redeem_b64.clone()),
                code: None,
                transfer_key: None,
                include_machine_key: None,
            })),
        )
        .await;
    assert_eq!(export_ans.status, 200, "{}", export_ans.text);
    assert_eq!(
        export_ans.header("x-workspace-fingerprint"),
        derived.fingerprint
    );
    let ciphertext = export_ans.bytes.clone();
    assert!(ciphertext.starts_with(b"OSWT"));
    assert!(!contains_bytes(&ciphertext, b"SENSITIVE_UPLOAD_MARKER"));
    assert!(!contains_bytes(&ciphertext, b"SECRET_PROVIDER_CREDENTIAL"));
    assert!(!contains_bytes(
        &ciphertext,
        b"VAULT_SECRET_KEY_BYTES_01234567"
    ));

    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                    redeem_token: Some(redeem_b64),
                    code: None,
                    transfer_key: None,
                    include_machine_key: None,
                })),
            )
            .await
            .status,
        409
    );

    (*derived.transfer_key, ciphertext)
}

#[tokio::test]
pub(crate) async fn sealed_export_and_atomic_restore_round_trip() {
    let source = app_with_key(11, "Source Primary", None, None).await;
    let source_session = source.sign_in().await;
    seed_workspace_files(&source);

    let src_db = Database::connect(&source.url).await.unwrap();
    src_db
        .settings()
        .set(&WORKSPACE_ROLE, &"primary".to_owned())
        .await
        .unwrap();
    src_db.close().await.unwrap();

    let (transfer_key, ciphertext) = mint_and_export_sealed_bundle(&source, &source_session).await;

    // 3. Atomic restore onto target server: 401 unsigned, 400 missing key header, 200 valid.
    let target = app_with_key(22, "Target Primary", None, None).await;
    let target_session = target.sign_in().await;
    let key_b64 = encode_token_b64(&transfer_key);

    assert_eq!(
        post_restore_bytes(&target, None, Some(&key_b64), false, ciphertext.clone())
            .await
            .status,
        401
    );
    assert_eq!(
        post_restore_bytes(
            &target,
            Some(target_session.tokens.access.as_str()),
            None,
            false,
            ciphertext.clone(),
        )
        .await
        .status,
        400
    );

    let restored = post_restore_bytes(
        &target,
        Some(target_session.tokens.access.as_str()),
        Some(&key_b64),
        false,
        ciphertext,
    )
    .await;
    assert_eq!(restored.status, 200, "{}", restored.text);
    let restore_reply: WorkspaceRestoreResponse = restored.read_as();
    assert!(restore_reply.restored);
    assert!(restore_reply.restart_required);
    assert!(!restore_reply.machine_key_restored);

    verify_restored_workspace_state(&target).await;
    verify_backup_endpoint_unchanged(&source, &source_session).await;
}

#[tokio::test]
async fn tampered_ciphertext_wrong_key_and_corrupt_archive_roll_back_cleanly() {
    let source = app_with_key(15, "Source Primary", None, None).await;
    let source_session = source.sign_in().await;
    seed_workspace_files(&source);

    let minted: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&source_session)
                .json(&json!({})),
        )
        .await
        .read_as();
    let derived = parse_transfer_code(&minted.code).unwrap();
    let ciphertext = source
        .call(
            Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                redeem_token: Some(encode_token_b64(&derived.redeem_token)),
                code: None,
                transfer_key: None,
                include_machine_key: None,
            })),
        )
        .await
        .bytes;

    // Seed pre-existing live state on target that MUST survive every invalid restore intact.
    let target = app_with_key(25, "Target Server", None, None).await;
    let target_session = target.sign_in().await;
    let bearer = target_session.tokens.access.as_str();
    fs::create_dir_all(target.dir().join("uploads")).unwrap();
    fs::write(target.dir().join("uploads/keep.txt"), b"DO_NOT_CORRUPT").unwrap();
    fs::create_dir_all(target.state.secret_links().secrets_dir()).unwrap();
    fs::write(
        target
            .state
            .secret_links()
            .secrets_dir()
            .join("connections-vault-key"),
        b"TARGET_EXISTING_VAULT",
    )
    .unwrap();
    let t_db = Database::connect(&target.url).await.unwrap();
    t_db.settings()
        .set(&WORKSPACE_ROLE, &"untouched".to_owned())
        .await
        .unwrap();
    t_db.close().await.unwrap();

    // Case A: Wrong transfer key.
    let wrong_key = encode_token_b64(&[0xfe_u8; 32]);
    let ans = post_restore_bytes(
        &target,
        Some(bearer),
        Some(&wrong_key),
        false,
        ciphertext.clone(),
    )
    .await;
    assert_eq!(ans.status, 400);

    // Case B: Flipped ciphertext byte.
    let good_key = encode_token_b64(&derived.transfer_key);
    let mut flipped = ciphertext.clone();
    flipped[40] ^= 0xff;
    let ans = post_restore_bytes(&target, Some(bearer), Some(&good_key), false, flipped).await;
    assert_eq!(ans.status, 400);

    // Case C: Truncated ciphertext stream.
    let truncated = ciphertext[..ciphertext.len() / 2].to_vec();
    let ans = post_restore_bytes(&target, Some(bearer), Some(&good_key), false, truncated).await;
    assert_eq!(ans.status, 400);

    // Case D: Validly AEAD-encrypted bundle containing corrupt non-SQLite `opensecond.db`.
    let alien_bundle = build_corrupt_sqlite_bundle(&derived.transfer_key);
    let ans = post_restore_bytes(&target, Some(bearer), Some(&good_key), false, alien_bundle).await;
    assert_eq!(ans.status, 400);

    // Verify zero corruption of existing data/secrets/SQLite database.
    assert_eq!(
        fs::read(target.dir().join("uploads/keep.txt")).unwrap(),
        b"DO_NOT_CORRUPT"
    );
    assert!(!target.dir().join("uploads/brief.txt").exists());
    assert_eq!(
        fs::read(
            target
                .state
                .secret_links()
                .secrets_dir()
                .join("connections-vault-key")
        )
        .unwrap(),
        b"TARGET_EXISTING_VAULT"
    );
    let t_db = Database::connect(&target.url).await.unwrap();
    assert_eq!(
        t_db.settings()
            .get(&WORKSPACE_ROLE)
            .await
            .unwrap()
            .as_deref(),
        Some("untouched")
    );
    t_db.close().await.unwrap();
}

fn build_corrupt_sqlite_bundle(key: &[u8; 32]) -> Vec<u8> {
    let fake_db = b"NOT A REAL SQLITE DATABASE PAYLOAD".to_vec();
    let sha = hex_lower(&Sha256::digest(&fake_db));
    let manifest = opensecond_api::workspace::WorkspaceManifest {
        format_version: opensecond_api::workspace::FORMAT_VERSION,
        created_at: "2026-12-17T12:00:00Z".to_owned(),
        source_machine_id: None,
        includes_machine_key: false,
        entries: vec![opensecond_api::workspace::WorkspaceManifestEntry {
            path: "opensecond.db".to_owned(),
            size: fake_db.len() as u64,
            sha256: sha.clone(),
        }],
        total_bytes: fake_db.len() as u64,
        sha256: manifest_digest(&[("opensecond.db", fake_db.len() as u64, &sha)]),
    };
    let manifest_bytes = serde_json::to_vec(&manifest).unwrap();

    let mut out = Vec::new();
    let enc = EncryptingWriter::new(&mut out, key, &OsRandom).unwrap();
    let gz = GzEncoder::new(enc, Compression::default());
    let mut tar = tar::Builder::new(gz);
    for (name, bytes) in [
        ("opensecond.db", fake_db),
        ("manifest.json", manifest_bytes),
    ] {
        let mut h = tar::Header::new_gnu();
        h.set_size(bytes.len() as u64);
        h.set_mode(0o644);
        h.set_cksum();
        tar.append_data(&mut h, name, bytes.as_slice()).unwrap();
    }
    tar.finish().unwrap();
    let enc = tar.into_inner().unwrap().finish().unwrap();
    enc.finish().unwrap();
    out
}

async fn assert_expired_ticket_rejected(
    source: &TestApp,
    session: &Session,
    target_pub: opensecond_identity::PublicKey,
) {
    let exp_ticket: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(session)
                .json(&json!({ "ttlSeconds": 60 })),
        )
        .await
        .read_as();
    let exp_derived = parse_transfer_code(&exp_ticket.code).unwrap();
    source.advance_minutes(2);

    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_EXPORT).json(&body(&WorkspaceExportRequest {
                    redeem_token: Some(encode_token_b64(&exp_derived.redeem_token)),
                    code: None,
                    transfer_key: None,
                    include_machine_key: None,
                })),
            )
            .await
            .status,
        401
    );

    let now_ms =
        UnixMillis::new(u64::try_from(source.clock_now().as_millisecond()).unwrap()).unwrap();
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Sign,
                    token: encode_token_b64(&exp_derived.handover_token),
                    target_public_key: target_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        401
    );
}

async fn assert_handover_demote_and_replay(
    source: &TestApp,
    target_pub: opensecond_identity::PublicKey,
    demote_token: &[u8; 32],
    now_ms: UnixMillis,
) {
    let demote_tok_b64 = encode_token_b64(demote_token);
    let demote_ans = source
        .call(
            Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                action: HandoverAction::Demote,
                token: demote_tok_b64.clone(),
                target_public_key: target_pub,
                relay_domain: None,
                time: now_ms,
            })),
        )
        .await;
    assert_eq!(demote_ans.status, 200);
    let demoted_body: WorkspaceHandoverResponse = demote_ans.read_as();
    assert!(demoted_body.demoted);

    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Demote,
                    token: demote_tok_b64,
                    target_public_key: target_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        409
    );

    let s_db = Database::connect(&source.url).await.unwrap();
    assert_eq!(
        s_db.settings()
            .get(&WORKSPACE_ROLE)
            .await
            .unwrap()
            .as_deref(),
        Some("runner")
    );
    assert_eq!(
        s_db.settings()
            .get(&PRIMARY_MACHINE_ID)
            .await
            .unwrap()
            .as_deref(),
        Some(target_pub.machine_id().to_string().as_str())
    );
    s_db.close().await.unwrap();
}

async fn assert_handover_sign_errors(
    source: &TestApp,
    session: &Session,
    src_pub: opensecond_identity::PublicKey,
    target_pub: opensecond_identity::PublicKey,
    now_ms: UnixMillis,
) {
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Sign,
                    token: "not_base64!".to_owned(),
                    target_public_key: target_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        400
    );
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Sign,
                    token: encode_token_b64(&[0xab_u8; 32]),
                    target_public_key: target_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        401
    );

    let fresh_two: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(session)
                .json(&json!({ "ttlSeconds": 600 })),
        )
        .await
        .read_as();
    let derived_two = parse_transfer_code(&fresh_two.code).unwrap();
    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Sign,
                    token: encode_token_b64(&derived_two.handover_token),
                    target_public_key: src_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        400
    );
}

#[tokio::test]
pub(crate) async fn transfer_code_ttl_and_handover_replay_rejected() {
    let source = app_with_key(31, "Source Primary", None, None).await;
    let session = source.sign_in().await;
    let src_pub = SecretKey::from_bytes(&[31_u8; 32]).public_key();
    let target_pub = SecretKey::from_bytes(&[32_u8; 32]).public_key();

    assert_expired_ticket_rejected(&source, &session, target_pub).await;

    let fresh: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&session)
                .json(&json!({ "ttlSeconds": 600 })),
        )
        .await
        .read_as();
    let derived = parse_transfer_code(&fresh.code).unwrap();
    let now_ms =
        UnixMillis::new(u64::try_from(source.clock_now().as_millisecond()).unwrap()).unwrap();

    assert_handover_sign_errors(&source, &session, src_pub, target_pub, now_ms).await;

    let sign_tok_b64 = encode_token_b64(&derived.handover_token);
    let sign_ans = source
        .call(
            Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                action: HandoverAction::Sign,
                token: sign_tok_b64.clone(),
                target_public_key: target_pub,
                relay_domain: None,
                time: now_ms,
            })),
        )
        .await;
    assert_eq!(sign_ans.status, 200, "{}", sign_ans.text);
    let signed: WorkspaceHandoverResponse = sign_ans.read_as();
    assert!(!signed.demoted);
    let stmt = KeyHandoverStatement::new(Role::Machine, src_pub, target_pub, now_ms);
    src_pub.verify(&stmt, &signed.old_signature).unwrap();

    assert_eq!(
        source
            .call(
                Call::post(paths::WORKSPACE_HANDOVER).json(&body(&WorkspaceHandoverRequest {
                    action: HandoverAction::Sign,
                    token: sign_tok_b64,
                    target_public_key: target_pub,
                    relay_domain: None,
                    time: now_ms,
                })),
            )
            .await
            .status,
        409
    );

    assert_handover_demote_and_replay(&source, target_pub, &derived.demote_token, now_ms).await;
}

async fn read_sse_events(app: &TestApp, token: &str, path: &str) -> Vec<WorkspaceMigrationEvent> {
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header("authorization", format!("Bearer {token}"))
        .body(Body::empty())
        .unwrap();
    let resp = app.send(req).await;
    assert_eq!(resp.status(), 200);
    assert_eq!(
        resp.headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .split(';')
            .next(),
        Some("text/event-stream")
    );
    let collected = tokio::time::timeout(Duration::from_secs(15), resp.into_body().collect())
        .await
        .unwrap()
        .unwrap()
        .to_bytes();
    let text = String::from_utf8(collected.to_vec()).unwrap();
    let mut events = Vec::new();
    let mut current_event = None;
    for line in text.lines() {
        if let Some(ev_name) = line.strip_prefix("event:") {
            current_event = Some(ev_name.trim().to_owned());
        } else if let Some(data) = line.strip_prefix("data:")
            && current_event.as_deref() == Some(WORKSPACE_MIGRATION_EVENT)
        {
            events.push(serde_json::from_str::<WorkspaceMigrationEvent>(data.trim()).unwrap());
        }
    }
    events
}

async fn assert_migration_route_auth_and_bad_requests(
    target: &TestApp,
    session: &Session,
    source_url: &str,
) {
    assert_eq!(
        target
            .call(Call::post(paths::WORKSPACE_MIGRATIONS).json(&json!({})))
            .await
            .status,
        401
    );
    assert_eq!(
        target
            .call(
                Call::post(paths::WORKSPACE_MIGRATIONS)
                    .token(session)
                    .json(&body(&StartMigrationRequest {
                        code: "not_a_code".to_owned(),
                        source_url: source_url.to_owned(),
                        promote_primary: true,
                        restore_machine_key: false,
                        directory_url: None,
                        relay_domain: None,
                        account_token: None,
                    })),
            )
            .await
            .status,
        400
    );
    assert_eq!(
        target
            .call(Call::get(&paths::workspace_migration("mig_missing")))
            .await
            .status,
        401
    );
    assert_eq!(
        target
            .call(Call::get(&paths::workspace_migration("mig_missing")).token(session))
            .await
            .status,
        404
    );
    assert_eq!(
        target
            .call(Call::get(&paths::workspace_migration_events("mig_missing")))
            .await
            .status,
        401
    );
    assert_eq!(
        target
            .call(Call::get(&paths::workspace_migration_events("mig_missing")).token(session))
            .await
            .status,
        404
    );
}

async fn assert_rollback_on_relay_conflict() {
    let refuse_router = Router::new().fallback(|| async {
        (
            StatusCode::CONFLICT,
            axum::Json(json!({ "error": "primary conflict", "code": "primary-conflict" })),
        )
    });
    let refuse_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let refuse_addr = refuse_listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(refuse_listener, refuse_router).await.unwrap();
    });

    let fresh_src = app_with_key(43, "Source Fresh", None, None).await;
    let fresh_session = fresh_src.sign_in().await;
    seed_workspace_files(&fresh_src);
    let fresh_tcp = spawn_server_tcp(&fresh_src).await;

    let rollback_target = app_with_key(44, "Rollback Target", None, None).await;
    let rollback_session = rollback_target.sign_in().await;
    fs::create_dir_all(rollback_target.dir().join("uploads")).unwrap();
    fs::write(
        rollback_target.dir().join("uploads/prior.txt"),
        b"KEEP_PRIOR_LIVE_FILE",
    )
    .unwrap();

    let t2: TransferCodeResponse = fresh_src
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&fresh_session)
                .json(&json!({ "sourceUrl": fresh_tcp.base_url })),
        )
        .await
        .read_as();
    let rb_job: WorkspaceMigrationJob = rollback_target
        .call(
            Call::post(paths::WORKSPACE_MIGRATIONS)
                .token(&rollback_session)
                .json(&body(&StartMigrationRequest {
                    code: t2.code,
                    source_url: fresh_tcp.base_url.clone(),
                    promote_primary: true,
                    restore_machine_key: false,
                    directory_url: Some(format!("http://{refuse_addr}")),
                    relay_domain: Some(RELAY_DOMAIN.parse().unwrap()),
                    account_token: None,
                })),
        )
        .await
        .read_as();
    let rb_events = read_sse_events(
        &rollback_target,
        rollback_session.tokens.access.as_str(),
        &paths::workspace_migration_events(&rb_job.id),
    )
    .await;
    assert_eq!(rb_events.last().unwrap().phase, MigrationPhase::RolledBack);
    assert_eq!(
        fs::read(rollback_target.dir().join("uploads/prior.txt")).unwrap(),
        b"KEEP_PRIOR_LIVE_FILE"
    );
    assert!(!rollback_target.dir().join("uploads/brief.txt").exists());
    fresh_tcp.shutdown().await;
}

#[tokio::test]
pub(crate) async fn migration_sse_streams_ordered_phases_through_completed_and_failure() {
    let source = app_with_key(41, "Source Primary", None, None).await;
    let source_session = source.sign_in().await;
    seed_workspace_files(&source);
    let source_tcp = spawn_server_tcp(&source).await;

    let target = app_with_key(42, "Target Primary", None, None).await;
    let target_session = target.sign_in().await;
    let bearer = target_session.tokens.access.as_str();

    assert_migration_route_auth_and_bad_requests(&target, &target_session, &source_tcp.base_url)
        .await;

    // 2. Failure scenario (non-destructive, run before restore swaps the database):
    //    valid syntax unknown code terminates in Failed.
    let fake_code = format!("oswt_{}", encode_token_b64(&[0xcd_u8; 32]));
    let fail_job: WorkspaceMigrationJob = target
        .call(
            Call::post(paths::WORKSPACE_MIGRATIONS)
                .token(&target_session)
                .json(&body(&StartMigrationRequest {
                    code: fake_code,
                    source_url: source_tcp.base_url.clone(),
                    promote_primary: true,
                    restore_machine_key: false,
                    directory_url: None,
                    relay_domain: None,
                    account_token: None,
                })),
        )
        .await
        .read_as();
    let fail_events = read_sse_events(
        &target,
        bearer,
        &paths::workspace_migration_events(&fail_job.id),
    )
    .await;
    assert_eq!(fail_events.last().unwrap().phase, MigrationPhase::Failed);

    // 3. Start valid migration and stream ordered SSE phases through Completed.
    let ticket: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&source_session)
                .json(&json!({ "sourceUrl": source_tcp.base_url })),
        )
        .await
        .read_as();
    let started = target
        .call(
            Call::post(paths::WORKSPACE_MIGRATIONS)
                .token(&target_session)
                .json(&body(&StartMigrationRequest {
                    code: ticket.code,
                    source_url: source_tcp.base_url.clone(),
                    promote_primary: true,
                    restore_machine_key: false,
                    directory_url: None,
                    relay_domain: None,
                    account_token: None,
                })),
        )
        .await;
    assert_eq!(started.status, 202, "{}", started.text);
    let job: WorkspaceMigrationJob = started.read_as();

    let events =
        read_sse_events(&target, bearer, &paths::workspace_migration_events(&job.id)).await;
    let phases: Vec<MigrationPhase> = events.iter().map(|e| e.phase).collect();
    for expected in [
        MigrationPhase::Preparing,
        MigrationPhase::Exporting,
        MigrationPhase::Transferring,
        MigrationPhase::Verifying,
        MigrationPhase::Restoring,
        MigrationPhase::Promoting,
        MigrationPhase::DemotingSource,
        MigrationPhase::Completed,
    ] {
        assert!(
            phases.contains(&expected),
            "missing {expected:?} in {phases:?}"
        );
    }
    assert_eq!(events.last().unwrap().phase, MigrationPhase::Completed);
    assert!(events.last().unwrap().bytes_transferred > 0);
    assert_eq!(
        events.last().unwrap().total_bytes,
        Some(events.last().unwrap().bytes_transferred)
    );
    assert!(events.windows(2).all(|w| w[0].seq < w[1].seq));

    let snapshot_ans = target
        .call(Call::get(&paths::workspace_migration(&job.id)).token(&target_session))
        .await;
    assert_eq!(snapshot_ans.status, 200);
    let snapshot: WorkspaceMigrationJob = snapshot_ans.read_as();
    assert_eq!(snapshot.phase, MigrationPhase::Completed);
    assert!(snapshot.manifest.is_some());

    assert_rollback_on_relay_conflict().await;
    source_tcp.shutdown().await;
}

async fn link_machine_in_directory(
    dir_url: &str,
    key: &SecretKey,
    name: &str,
    role: &str,
    home_id: Option<String>,
) {
    let client = http_client();
    let link = SignedLink::sign(
        key,
        MachineName::cut(name).unwrap(),
        AccountId::new(TEST_ACCOUNT).unwrap(),
        RELAY_DOMAIN.parse().unwrap(),
        UnixMillis::new(current_epoch_ms()).unwrap(),
    );
    let mut val = serde_json::to_value(link).unwrap();
    val["role"] = json!(role);
    if let Some(home) = home_id {
        val["homeMachineId"] = json!(home);
    }
    let resp = client
        .post(format!("{dir_url}/v1/machines"))
        .bearer_auth("test-account-token")
        .json(&val)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), 200);
}

async fn assert_directory_primary_cutover(
    dir_url: &str,
    old_key: &SecretKey,
    dev_key: &SecretKey,
    new_key: &SecretKey,
) {
    let client = http_client();
    let list: MachineList = client
        .get(format!("{dir_url}/v1/machines"))
        .bearer_auth("test-account-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();

    let find = |id| {
        list.machines
            .iter()
            .find(|m| *m.machine.id() == id)
            .unwrap()
    };
    assert_eq!(
        list.machines
            .iter()
            .filter(|m| m.role == MachineRole::Primary)
            .count(),
        1
    );
    assert_eq!(find(new_key.machine_id()).role, MachineRole::Primary);
    assert_eq!(find(old_key.machine_id()).role, MachineRole::Runner);
    assert_eq!(
        find(old_key.machine_id()).home_machine_id,
        Some(new_key.machine_id())
    );
    assert_eq!(
        find(dev_key.machine_id()).home_machine_id,
        Some(new_key.machine_id())
    );

    // Handover endpoint returns verifiable signed handover record.
    let record: PrimaryHandoverRecord = client
        .get(format!(
            "{dir_url}/v1/machines/{}/handover",
            old_key.machine_id()
        ))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    record.verify().unwrap();
    assert_eq!(record.new_machine_id, new_key.machine_id());
}

#[tokio::test]
async fn end_to_end_relay_primary_promotion_and_old_primary_demotion() {
    let relay_tmp = tempfile::tempdir().unwrap();
    let (_dir_addr, dir_url, _dir) = spawn_relay_directory(relay_tmp.path()).await;

    let old_key = SecretKey::from_bytes(&[51_u8; 32]);
    let dev_key = SecretKey::from_bytes(&[52_u8; 32]);
    let new_key = SecretKey::from_bytes(&[53_u8; 32]);

    link_machine_in_directory(&dir_url, &old_key, "Old Primary", "primary", None).await;
    link_machine_in_directory(
        &dir_url,
        &dev_key,
        "Joined Laptop",
        "device",
        Some(old_key.machine_id().to_string()),
    )
    .await;

    let source = app_with_key(51, "Old Primary", None, None).await;
    let source_session = source.sign_in().await;
    seed_workspace_files(&source);
    let source_tcp = spawn_server_tcp(&source).await;

    let target = app_with_key(
        53,
        "Promoted VPS",
        Some(dir_url.clone()),
        Some(RELAY_DOMAIN.parse().unwrap()),
    )
    .await;
    let target_session = target.sign_in().await;

    let ticket: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&source_session)
                .json(&json!({ "sourceUrl": source_tcp.base_url })),
        )
        .await
        .read_as();

    let job: WorkspaceMigrationJob = target
        .call(
            Call::post(paths::WORKSPACE_MIGRATIONS)
                .token(&target_session)
                .json(&body(&StartMigrationRequest {
                    code: ticket.code,
                    source_url: source_tcp.base_url.clone(),
                    promote_primary: true,
                    restore_machine_key: false,
                    directory_url: None,
                    relay_domain: None,
                    account_token: Some("test-account-token".to_owned()),
                })),
        )
        .await
        .read_as();
    let events = read_sse_events(
        &target,
        target_session.tokens.access.as_str(),
        &paths::workspace_migration_events(&job.id),
    )
    .await;
    assert_eq!(
        events.last().unwrap().phase,
        MigrationPhase::Completed,
        "{events:?}"
    );

    assert_directory_primary_cutover(&dir_url, &old_key, &dev_key, &new_key).await;

    // Source server locally persisted its demoted `runner` role.
    let src_db = Database::connect(&source.url).await.unwrap();
    assert_eq!(
        src_db
            .settings()
            .get(&WORKSPACE_ROLE)
            .await
            .unwrap()
            .as_deref(),
        Some("runner")
    );
    src_db.close().await.unwrap();

    source_tcp.shutdown().await;
}

#[tokio::test]
async fn join_primary_preboot_hydrates_and_promotes_new_server() {
    use clap::Parser as _;

    let relay_tmp = tempfile::tempdir().unwrap();
    let (_dir_addr, dir_url, _dir) = spawn_relay_directory(relay_tmp.path()).await;
    let old_key = SecretKey::from_bytes(&[61_u8; 32]);
    link_machine_in_directory(&dir_url, &old_key, "Old Primary", "primary", None).await;

    let source = app_with_key(61, "Old Primary", None, None).await;
    let source_session = source.sign_in().await;
    seed_workspace_files(&source);
    let source_tcp = spawn_server_tcp(&source).await;

    let ticket: TransferCodeResponse = source
        .call(
            Call::post(paths::WORKSPACE_TRANSFER_CODE)
                .token(&source_session)
                .json(&json!({ "sourceUrl": source_tcp.base_url })),
        )
        .await
        .read_as();

    let target_root = tempfile::tempdir().unwrap();
    let target_db = target_root.path().join("opensecond.db");
    let target_secrets = target_root.path().join("secrets");
    let target_key_path = target_root.path().join("machine.key");
    let target_db_url = DatabaseUrl::from_path(&target_db).unwrap().to_string();
    let join_spec = format!("{}#{}", source_tcp.base_url, ticket.code);
    let relay_uplink = format!("wss://{RELAY_DOMAIN}/v1/uplink");

    let cli = Cli::try_parse_from([
        "opensecond-server",
        "--listen",
        "127.0.0.1:0",
        "--database-url",
        &target_db_url,
        "--secrets-dir",
        target_secrets.to_str().unwrap(),
        "--machine-key",
        target_key_path.to_str().unwrap(),
        "--machine-name",
        "Bootstrapped Primary",
        "--relay",
        &relay_uplink,
        "--directory-url",
        &dir_url,
        "--join-primary",
        &join_spec,
    ])
    .unwrap();
    let ServerCommand::Serve(config) = cli.into_command() else {
        panic!("expected default Serve command");
    };
    config.check().unwrap();

    opensecond_server::services::workspace_transfer::run_join_primary(&config)
        .await
        .unwrap();

    // Hydrated DB, DATA_ENTRIES, and secrets are present; serving_key boots without Mismatch error.
    assert_eq!(
        fs::read(target_root.path().join("uploads/brief.txt")).unwrap(),
        b"SENSITIVE_UPLOAD_MARKER"
    );
    assert_eq!(
        fs::read(target_secrets.join("connections-vault-key")).unwrap(),
        b"VAULT_SECRET_KEY_BYTES_01234567"
    );
    verify_sqlite_integrity(&target_db).await.unwrap();
    let db = Database::connect(&config.database.url).await.unwrap();
    let serving = identity::serving_key(&target_key_path, &db.settings(), false)
        .await
        .unwrap();
    assert_eq!(
        db.settings().get(&WORKSPACE_ROLE).await.unwrap().as_deref(),
        Some("primary")
    );
    db.close().await.unwrap();

    // Relay cutover promoted the newly generated target key and demoted old_key.
    let list: MachineList = http_client()
        .get(format!("{dir_url}/v1/machines"))
        .bearer_auth("test-account-token")
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    let primaries: HashSet<_> = list
        .machines
        .iter()
        .filter(|m| m.role == MachineRole::Primary)
        .map(|m| m.machine.id())
        .collect();
    assert_eq!(primaries.len(), 1);
    assert!(primaries.contains(&serving.machine_id()));

    source_tcp.shutdown().await;
}
