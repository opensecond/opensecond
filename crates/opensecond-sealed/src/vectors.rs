//! The vectors of `docs/sealed.md`, in `crates/opensecond-api/tests/fixtures/connect/sealed/`.
//!
//! Each test here makes one file from fixed keys, ephemerals and scalars, and checks it against
//! the committed one; `OPENSECOND_BLESS=1` writes them instead. snow makes every Noise byte, so the
//! TypeScript state machine is checked against it. Nothing in them is a real key.

use std::path::PathBuf;

use curve25519_dalek::scalar::Scalar;
use opensecond_identity::{
    CodeHash, Host, MachineId, RelayTicketStatement, Role, Scheme, SealedStaticStatement,
    SecretKey, Statement, TicketId, UnixMillis, sealed_confirm, sealed_pair_channel,
    sealed_prologue,
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256, Sha512 as Sha512Digest};

use crate::cpace::{
    DSI, generator, generator_string, isk, scalar_from_bytes, scalar_mult_vfy, share,
};
use crate::extensions::Extensions;
use crate::noise::{Side, handshake};
use crate::pairing::{DevicePairing, MachinePairing};
use crate::preamble::{after_refusal, device_preamble, offer, refusal};
use crate::record::{Accept, AcceptKind, Close, CloseCode, Record, Ticket};
use crate::static_key::StaticKey;
use crate::{
    Decision, Device, DeviceConfig, DeviceError, DeviceEvent, Machine, MachineConfig, MachineError,
    MachineEvent,
};

const TIME: u64 = 1_795_561_073_000;
const HOUR: u64 = 3_600_000;
const DOMAIN: &str = "relay.example";

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut out, byte| {
        write!(out, "{byte:02x}").unwrap();
        out
    })
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn sha(label: &str) -> [u8; 32] {
    Sha256::digest(label.as_bytes()).into()
}

fn at(millis: u64) -> UnixMillis {
    UnixMillis::new(millis).unwrap()
}

/// `value` with every object's keys in order: the same bytes whether or not `serde_json` keeps
/// insertion order (a feature another crate in a workspace build may turn on).
fn sorted(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            Value::Object(
                keys.into_iter()
                    .map(|key| (key.clone(), sorted(&map[key])))
                    .collect(),
            )
        }
        Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
        other => other.clone(),
    }
}

/// Checks `value` against the committed file, or writes it with `OPENSECOND_BLESS=1`.
fn check(name: &str, value: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../opensecond-api/tests/fixtures/connect/sealed")
        .join(name);
    let text = serde_json::to_string_pretty(&sorted(value)).unwrap() + "\n";
    if std::env::var_os("OPENSECOND_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("{name} is missing: run with OPENSECOND_BLESS=1"));
    // A checkout may turn the file's line endings into CRLF (Windows); they aren't its content.
    assert!(
        committed.replace("\r\n", "\n") == text,
        "{name} differs from what the code makes: run with OPENSECOND_BLESS=1 and review the diff"
    );
}

/// The keys every file uses.
struct Keys {
    machine: SecretKey,
    device: SecretKey,
    other: SecretKey,
    machine_static: [u8; 32],
    device_static: [u8; 32],
    machine_ephemeral: [u8; 32],
    device_ephemeral: [u8; 32],
}

fn keys() -> Keys {
    Keys {
        machine: SecretKey::from_bytes(&sha("opensecond test vector key: machine")),
        device: SecretKey::from_bytes(&sha("opensecond test vector key: device")),
        other: SecretKey::from_bytes(&sha("opensecond test vector key: other machine")),
        machine_static: sha("opensecond test vector static secret: machine"),
        device_static: sha("opensecond test vector static secret: device"),
        machine_ephemeral: sha("opensecond test vector ephemeral secret: machine"),
        device_ephemeral: sha("opensecond test vector ephemeral secret: device"),
    }
}

fn relay_host() -> Host {
    Host::normalize(DOMAIN, Scheme::Https).unwrap()
}

fn expires() -> UnixMillis {
    at(TIME + 48 * HOUR)
}

fn machine_static(k: &Keys) -> StaticKey {
    StaticKey::from_secret(&k.machine, Role::Machine, k.machine_static, expires())
}

fn device_static(k: &Keys) -> StaticKey {
    StaticKey::from_secret(&k.device, Role::Device, k.device_static, expires())
}

fn device_config(k: &Keys) -> DeviceConfig {
    DeviceConfig {
        static_key: device_static(k),
        machine: k.machine.machine_id(),
        relay_host: relay_host(),
        pinned: Some(k.machine.public_key()),
        version: 1,
    }
}

fn machine_config(k: &Keys) -> MachineConfig {
    MachineConfig {
        static_key: machine_static(k),
        machine: k.machine.machine_id(),
        relay_host: relay_host(),
        speaks: vec![1],
    }
}

fn device(k: &Keys, config: DeviceConfig) -> Device {
    Device::start(config, at(TIME), Some(&k.device_ephemeral)).unwrap()
}

fn machine(k: &Keys, config: MachineConfig) -> Machine {
    Machine::start(config, Some(k.machine_ephemeral))
}

fn ticket(k: &Keys) -> Ticket {
    let id = TicketId::from_bytes(
        sha("opensecond test vector ticket")[..16]
            .try_into()
            .unwrap(),
    );
    let expires = at(TIME + 24 * HOUR);
    let statement =
        RelayTicketStatement::new(k.machine.machine_id(), DOMAIN.parse().unwrap(), id, expires);
    Ticket {
        id,
        expires,
        signature: k.machine.sign(&statement),
    }
}

/// Where every file's keys come from: keys.json, which alone holds them.
fn config_json(_: &Keys) -> Value {
    json!({"keys": "keys.json", "relayDomain": DOMAIN, "now": TIME, "staticExpires": expires().get()})
}

/// A handshake run to the machine's decision; the bytes each way.
struct Run {
    device: Device,
    machine: Machine,
    to_machine: Vec<Vec<u8>>,
    to_device: Vec<Vec<u8>>,
}

fn run(k: &Keys) -> Run {
    let mut device = device(k, device_config(k));
    let mut machine = machine(k, machine_config(k));
    let first = device.take_output();
    machine.receive(&first, at(TIME)).unwrap();
    let second = machine.take_output();
    device.receive(&second, at(TIME)).unwrap();
    let third = device.take_output();
    machine.receive(&third, at(TIME)).unwrap();
    assert!(matches!(
        machine.poll_event(),
        Some(MachineEvent::Hello { .. })
    ));
    Run {
        device,
        machine,
        to_machine: vec![first, third],
        to_device: vec![second],
    }
}

fn accept_device(run: &mut Run, k: &Keys) -> Vec<u8> {
    run.machine
        .decide(Decision::Accept {
            kind: AcceptKind::Device,
            ticket: Some(ticket(k)),
        })
        .unwrap();
    let bytes = run.machine.take_output();
    run.device.receive(&bytes, at(TIME)).unwrap();
    assert!(matches!(
        run.device.poll_event(),
        Some(DeviceEvent::Accepted { .. })
    ));
    bytes
}

#[test]
fn keys_json() {
    let k = keys();
    let public = |secret: &[u8; 32]| {
        hex(&curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(*secret).to_bytes())
    };
    check(
        "keys.json",
        &json!({
            "description": "Keys of the sealed vectors, from fixed labels (never use them for anything else). Identity keys are Ed25519 (the seed is RFC 8032's secret key; the same machine and device keys as ../keys.json); static and ephemeral keys are X25519 scalars (clamped as RFC 7748 says), with their public halves. Every file uses these, the relay domain relay.example and the clock 1795561073000.",
            "relayDomain": DOMAIN,
            "now": TIME,
            "identity": {
                "machine": {"label": "opensecond test vector key: machine", "seed": hex(&k.machine.to_bytes()[..]), "public": hex(k.machine.public_key().as_bytes()), "machineId": k.machine.machine_id().to_string()},
                "device": {"label": "opensecond test vector key: device", "seed": hex(&k.device.to_bytes()[..]), "public": hex(k.device.public_key().as_bytes())},
                "otherMachine": {"label": "opensecond test vector key: other machine", "seed": hex(&k.other.to_bytes()[..]), "public": hex(k.other.public_key().as_bytes()), "machineId": k.other.machine_id().to_string()},
            },
            "static": {
                "machine": {"label": "opensecond test vector static secret: machine", "scalar": hex(&k.machine_static), "public": public(&k.machine_static), "expires": expires().get()},
                "device": {"label": "opensecond test vector static secret: device", "scalar": hex(&k.device_static), "public": public(&k.device_static), "expires": expires().get()},
            },
            "ephemeral": {
                "machine": {"label": "opensecond test vector ephemeral secret: machine", "scalar": hex(&k.machine_ephemeral), "public": public(&k.machine_ephemeral)},
                "device": {"label": "opensecond test vector ephemeral secret: device", "scalar": hex(&k.device_ephemeral), "public": public(&k.device_ephemeral)},
            },
        }),
    );
}

/// The community vector for this protocol name, from snow 0.10.0's `tests/vectors/cacophony.txt`
/// (snow is MIT OR Apache-2.0; the vectors are the cacophony project's).
fn cacophony() -> Value {
    json!({
        "protocol_name": "Noise_XX_25519_ChaChaPoly_SHA256",
        "init_prologue": "4a6f686e2047616c74",
        "init_static": "e61ef9919cde45dd5f82166404bd08e38bceb5dfdfded0a34c8df7ed542214d1",
        "init_ephemeral": "893e28b9dc6ca8d611ab664754b8ceb7bac5117349a4439a6b0569da977c464a",
        "resp_prologue": "4a6f686e2047616c74",
        "resp_static": "4a3acbfdb163dec651dfa3194dece676d437029c62a408b4c5ea9114246e4893",
        "resp_ephemeral": "bbdb4cdbd309f1a1f2e1456967fe288cadd6f712d65dc7b7793d5e63da6b375b",
        "handshake_hash": "c8e5f64e846193be2a834104c2a009868d6c9f3bd3c186299888b488b2f1f58e",
        "messages": [
            {"payload": "4c756477696720766f6e204d69736573", "ciphertext": "ca35def5ae56cec33dc2036731ab14896bc4c75dbb07a61f879f8e3afa4c79444c756477696720766f6e204d69736573"},
            {"payload": "4d757272617920526f746862617264", "ciphertext": "95ebc60d2b1fa672c1f46a8aa265ef51bfe38e7ccb39ec5be34069f14480884381cbad1f276e038c48378ffce2b65285e08d6b68aaa3629a5a8639392490e5b9bd5269c2f1e4f488ed8831161f19b7815528f8982ffe09be9b5c412f8a0db50f8814c7194e83f23dbd8d162c9326ad"},
            {"payload": "462e20412e20486179656b", "ciphertext": "c7195ffacac1307ff99046f219750fc47693e23c3cb08b89c2af808b444850a80ae475b9df0f169ae80a89be0865b57f58c9fea0d4ec82a286427402f113e4b6ae769a1d95941d49b25030"},
            {"payload": "4361726c204d656e676572", "ciphertext": "96763ed773f8e47bb3712f0e29b3060ffc956ffc146cee53d5e1df"},
            {"payload": "4a65616e2d426170746973746520536179", "ciphertext": "3e40f15f6f3a46ae446b253bf8b1d9ffb6ed9b174d272328ff91a7e2e5c79c07f5"},
            {"payload": "457567656e2042f6686d20766f6e2042617765726b", "ciphertext": "eb3f3515110702e047a6c9da4478b6ead94873c11c0f2d710ddb3f09fce024b3a58502ae3f"},
        ],
    })
}

/// Runs a Noise vector with this crate's resolver: messages alternate, the first three are the
/// handshake, then transport messages; returns the messages made and the handshake hash.
fn noise_run(
    prologue: &[u8],
    init: ([u8; 32], [u8; 32]),
    resp: ([u8; 32], [u8; 32]),
    payloads: &[Vec<u8>],
) -> (Vec<Vec<u8>>, Vec<u8>) {
    let mut i = handshake(Side::Initiator, prologue, &init.0, Some(&init.1)).unwrap();
    let mut r = handshake(Side::Responder, prologue, &resp.0, Some(&resp.1)).unwrap();
    let mut out = Vec::new();
    let mut buffer = vec![0_u8; 65_535];
    let mut read = vec![0_u8; 65_535];
    for (n, payload) in payloads.iter().take(3).enumerate() {
        let (sender, receiver) = if n % 2 == 0 {
            (&mut i, &mut r)
        } else {
            (&mut r, &mut i)
        };
        let length = sender.write_message(payload, &mut buffer).unwrap();
        let got = receiver.read_message(&buffer[..length], &mut read).unwrap();
        assert_eq!(&read[..got], &payload[..]);
        out.push(buffer[..length].to_vec());
    }
    let hash = i.get_handshake_hash().to_vec();
    assert_eq!(hash, r.get_handshake_hash());
    let mut i = i.into_transport_mode().unwrap();
    let mut r = r.into_transport_mode().unwrap();
    for (n, payload) in payloads.iter().enumerate().skip(3) {
        let (sender, receiver) = if n % 2 == 0 {
            (&mut i, &mut r)
        } else {
            (&mut r, &mut i)
        };
        let length = sender.write_message(payload, &mut buffer).unwrap();
        let got = receiver.read_message(&buffer[..length], &mut read).unwrap();
        assert_eq!(&read[..got], &payload[..]);
        out.push(buffer[..length].to_vec());
    }
    (out, hash)
}

fn arr(text: &str) -> [u8; 32] {
    unhex(text).try_into().unwrap()
}

#[test]
fn noise_cacophony_json() {
    let vector = cacophony();
    let payloads: Vec<Vec<u8>> = vector["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| unhex(m["payload"].as_str().unwrap()))
        .collect();
    let s = |key: &str| arr(vector[key].as_str().unwrap());
    let (messages, hash) = noise_run(
        &unhex(vector["init_prologue"].as_str().unwrap()),
        (s("init_static"), s("init_ephemeral")),
        (s("resp_static"), s("resp_ephemeral")),
        &payloads,
    );
    for (made, expected) in messages.iter().zip(vector["messages"].as_array().unwrap()) {
        assert_eq!(hex(made), expected["ciphertext"].as_str().unwrap());
    }
    assert_eq!(hex(&hash), vector["handshake_hash"].as_str().unwrap());
    check(
        "noise-cacophony.json",
        &json!({
            "description": "The community vector for Noise_XX_25519_ChaChaPoly_SHA256, copied from snow 0.10.0's tests/vectors/cacophony.txt (snow is MIT OR Apache-2.0; the vectors come from the cacophony project). Messages alternate initiator, responder; the first three are the handshake, then transport messages. Statics and ephemerals are X25519 secrets.",
            "vectors": [vector],
        }),
    );
}

#[test]
fn noise_xx_json() {
    let k = keys();
    let prologue = sealed_prologue(&k.machine.machine_id(), &relay_host());
    let payloads: Vec<Vec<u8>> = vec![
        vec![],
        vec![],
        vec![],
        b"first, device to machine".to_vec(),
        b"first, machine to device".to_vec(),
        b"second, device to machine".to_vec(),
    ];
    let mut vectors = Vec::new();
    for (name, prologue) in [
        ("with the sealed prologue", prologue.clone()),
        ("without a prologue", Vec::new()),
    ] {
        let (messages, hash) = noise_run(
            &prologue,
            (k.device_static, k.device_ephemeral),
            (k.machine_static, k.machine_ephemeral),
            &payloads,
        );
        vectors.push(json!({
            "name": name,
            "protocol_name": crate::PROTOCOL,
            "init_prologue": hex(&prologue),
            "init_static": hex(&k.device_static),
            "init_ephemeral": hex(&k.device_ephemeral),
            "resp_prologue": hex(&prologue),
            "resp_static": hex(&k.machine_static),
            "resp_ephemeral": hex(&k.machine_ephemeral),
            "handshake_hash": hex(&hash),
            "messages": payloads.iter().zip(&messages).map(|(p, c)| json!({"payload": hex(p), "ciphertext": hex(c)})).collect::<Vec<_>>(),
        }));
    }
    check(
        "noise-xx.json",
        &json!({
            "description": "Generated with snow 0.10: Noise_XX_25519_ChaChaPoly_SHA256 with keys.json's device (initiator) and machine (responder) static and ephemeral secrets, empty handshake payloads, then transport messages. In cacophony's format.",
            "vectors": vectors,
        }),
    );
}

/// Curve25519's points of small order, as u-coordinates (and their non-canonical spellings
/// above p), little-endian: every key agreement with them gives zeros.
fn low_order() -> Vec<(&'static str, [u8; 32])> {
    let p_minus_1 = arr("ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
    let p = arr("edffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
    let p_plus_1 = arr("eeffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f");
    let mut one = [0_u8; 32];
    one[0] = 1;
    vec![
        ("0 (order 4)", [0; 32]),
        ("1 (order 1)", one),
        (
            "an order-8 point",
            arr("e0eb7a7c3b41b8ae1656e3faf19fc46ada098deb9c32b1fd866205165f49b800"),
        ),
        (
            "the other order-8 point",
            arr("5f9c95bca3508c24b1d0b1559c83ef5b04445cc4581c8e86d8224eddd09f1157"),
        ),
        ("p - 1 (order 2)", p_minus_1),
        ("p, which is 0", p),
        ("p + 1, which is 1", p_plus_1),
    ]
}

#[test]
fn x25519_zero_json() {
    let k = keys();
    let mut cases = Vec::new();
    for (name, point) in low_order() {
        // As e in message 1: the machine's ee gives zeros, and it ends the stream.
        let mut message1 = device_preamble(1).to_vec();
        message1.extend_from_slice(&[0, 32]);
        message1.extend_from_slice(&point);
        let mut m = machine(&k, machine_config(&k));
        assert_eq!(
            m.receive(&message1, at(TIME)),
            Err(MachineError::Cut),
            "{name}"
        );
        assert_eq!(m.take_output(), Vec::<u8>::new());
        // As e in message 2: the device's ee gives zeros: `handshake`.
        let mut d = device(&k, device_config(&k));
        let mut m = machine(&k, machine_config(&k));
        m.receive(&d.take_output(), at(TIME)).unwrap();
        let mut message2 = m.take_output();
        message2[7..39].copy_from_slice(&point);
        assert_eq!(
            d.receive(&message2, at(TIME)).unwrap_err().error,
            DeviceError::Handshake,
            "{name}"
        );
        // As a static key s: any key agreement with it gives zeros.
        let mut dh_out = [0_u8; 32];
        let resolved = snow::resolvers::CryptoResolver::resolve_dh(
            &crate::noise::Resolver,
            &snow::params::DHChoice::Curve25519,
        );
        let mut dh = resolved.unwrap();
        dh.set(&k.machine_static);
        assert_eq!(dh.dh(&point, &mut dh_out), Err(snow::Error::Dh), "{name}");
        cases.push(json!({
            "name": name,
            "point": hex(&point),
            "asMessage1E": {"toMachine": hex(&message1), "result": "the machine ends the stream, with no record"},
            "asMessage2E": {"toDevice": hex(&message2), "error": "handshake"},
            "asStatic": {"error": "handshake", "why": "es or se with it gives zeros, so the handshake fails as for e"},
        }));
    }
    check(
        "x25519-zero.json",
        &json!({
            "description": "Low-order X25519 points as e and s: every key agreement with one gives 32 zero bytes, which fails (docs/sealed.md, Key agreement). asMessage1E is the device's preamble and a message 1 whose e is the point: the machine ends the stream. asMessage2E is the machine's preamble and message 2 (from keys.json's keys) with e replaced by the point, for a device started with keys.json's device keys and ephemeral: it fails with handshake.",
            "cases": cases,
        }),
    );
}

#[test]
fn static_statement_json() {
    let k = keys();
    let made = |role: Role, key: &SecretKey, secret: &[u8; 32], expires: u64| {
        let public =
            curve25519_dalek::montgomery::MontgomeryPoint::mul_base_clamped(*secret).to_bytes();
        let statement = SealedStaticStatement::new(role, public, at(expires));
        (public, statement.to_bytes(), key.sign(&statement))
    };
    let mut cases = Vec::new();
    for (name, role, key, secret) in [
        (
            "the machine's",
            Role::Machine,
            &k.machine,
            &k.machine_static,
        ),
        ("the device's", Role::Device, &k.device, &k.device_static),
    ] {
        let (public, bytes, signature) = made(role, key, secret, expires().get());
        cases.push(json!({"name": name, "role": role.as_str(), "identity": hex(key.public_key().as_bytes()), "static": hex(&public), "expires": expires().get(), "bytes": hex(&bytes), "signature": hex(&signature.to_bytes())}));
    }
    let (public, _, signature) = made(
        Role::Machine,
        &k.machine,
        &k.machine_static,
        expires().get(),
    );
    let hello = |identity: &SecretKey, expires: u64, signature: opensecond_identity::Signature| {
        crate::hello::Hello {
            identity: identity.public_key(),
            expires: at(expires),
            signature,
            extensions: Extensions::new(),
        }
    };
    let mut checks = Vec::new();
    let mut verdict = |name: &str, h: &crate::hello::Hello, role: Role, now: u64, expect: &str| {
        let result = match h.check(role, &public, at(now)) {
            Ok(()) => "ok",
            Err(crate::hello::StatementError::Signature) => "signature",
            Err(crate::hello::StatementError::Window(
                opensecond_identity::StaticWindowError::Expired,
            )) => "expired",
            Err(crate::hello::StatementError::Window(_)) => "tooFarAhead",
        };
        assert_eq!(result, expect, "{name}");
        checks.push(json!({"name": name, "hello": hex(&h.encode()), "static": hex(&public), "role": role.as_str(), "now": now, "expect": expect}));
    };
    let good = hello(&k.machine, expires().get(), signature);
    verdict("the machine's, now", &good, Role::Machine, TIME, "ok");
    verdict("role swapped", &good, Role::Device, TIME, "signature");
    let other_signed = {
        let statement = SealedStaticStatement::new(Role::Machine, public, expires());
        hello(&k.machine, expires().get(), k.other.sign(&statement))
    };
    verdict(
        "signed by another key",
        &other_signed,
        Role::Machine,
        TIME,
        "signature",
    );
    verdict(
        "just inside the leeway",
        &good,
        Role::Machine,
        expires().get() + 24 * HOUR - 1,
        "ok",
    );
    verdict(
        "expired past the leeway",
        &good,
        Role::Machine,
        expires().get() + 24 * HOUR,
        "expired",
    );
    let (_, _, far_signature) = made(
        Role::Machine,
        &k.machine,
        &k.machine_static,
        TIME + 72 * HOUR + 1,
    );
    let far = hello(&k.machine, TIME + 72 * HOUR + 1, far_signature);
    verdict(
        "expiring more than 72 hours ahead",
        &far,
        Role::Machine,
        TIME,
        "tooFarAhead",
    );
    check(
        "static-statement.json",
        &json!({
            "description": "statement(\"opensecond sealed static v1\", [role, static public key, expires]) for both roles, signed by keys.json's identity keys, and a verifier's checks of a hello (docs/sealed.md): the signature under the hello's identity key for the expected role and the handshake's static key; expires + 24 h later than now; expires at most 72 h after now. expect: ok, signature, expired, tooFarAhead.",
            "statements": cases,
            "checks": checks,
        }),
    );
}

#[test]
fn prologue_json() {
    let k = keys();
    let id = k.machine.machine_id();
    let mut cases = Vec::new();
    for (input, why) in [
        ("relay.example", "the relay domain"),
        ("relay.example:443", "the default port is dropped"),
        ("relay.example:8443", "another port is kept"),
        ("Relay.Example", "uppercase input, lowercased"),
        ("bücher.example", "an IDNA name, as its A-label"),
    ] {
        let host = Host::normalize(input, Scheme::Https).unwrap();
        cases.push(json!({"machineId": id.to_string(), "input": input, "host": host.as_str(), "why": why, "bytes": hex(&sealed_prologue(&id, &host))}));
    }
    let docs_id: MachineId = "aaaabbbbccccddddeeeeffffgggghhhh".parse().unwrap();
    let docs_host = Host::normalize("relay.example.org", Scheme::Https).unwrap();
    let docs = sealed_prologue(&docs_id, &docs_host);
    assert_eq!(docs.len(), 96);
    cases.push(json!({"machineId": docs_id.to_string(), "input": "relay.example.org", "host": docs_host.as_str(), "why": "sealed.md's example", "bytes": hex(&docs)}));
    check(
        "prologue.json",
        &json!({
            "description": "statement(\"opensecond sealed prologue v1\", [machine id, \"relay\", route host]): the Noise prologue. The host is the relay domain in api.md's host normal form with wss treated as https (lowercase, IDNA A-labels, the port dropped when it is 443).",
            "cases": cases,
        }),
    );
}

#[test]
fn preamble_json() {
    let offers = [
        (
            vec![1_u8],
            Some(vec![1_u8]),
            None,
            Some(1_u8),
            "the list names the device's version",
        ),
        (
            vec![1, 2],
            Some(vec![1]),
            None,
            Some(1),
            "the highest the list names",
        ),
        (
            vec![1, 2],
            None,
            None,
            Some(2),
            "without a list (a pairing link, the account's list): the highest the device speaks",
        ),
        (
            vec![1],
            Some(vec![2]),
            None,
            None,
            "no version both speak: no relay route",
        ),
        (
            vec![1, 2],
            Some(vec![1, 2]),
            Some(2),
            Some(2),
            "at the floor",
        ),
    ];
    let offers: Vec<Value> = offers
        .into_iter()
        .map(|(speaks, listed, floor, expect, why)| {
            assert_eq!(
                offer(&speaks, listed.as_deref(), floor).ok(),
                expect,
                "{why}"
            );
            json!({"speaks": speaks, "listed": listed, "floor": floor, "offer": expect, "why": why})
        })
        .collect();
    let refusals = [
        (
            vec![1_u8, 2],
            vec![1_u8],
            None,
            Some(1_u8),
            "the highest both speak, once",
        ),
        (
            vec![1, 2],
            vec![1],
            Some(2),
            None,
            "a refused downgrade: below the floor this machine proved",
        ),
        (vec![2], vec![1], None, None, "nothing in common: version"),
    ];
    let refusals: Vec<Value> = refusals
        .into_iter()
        .map(|(speaks, machine, floor, expect, why)| {
            assert_eq!(after_refusal(&speaks, &machine, floor).ok(), expect, "{why}");
            json!({"speaks": speaks, "machineSpeaks": machine, "floor": floor, "retry": expect, "why": why})
        })
        .collect();
    check(
        "preamble.json",
        &json!({
            "description": "Preambles (docs/sealed.md): the device's \"embh\" and its version, the machine's answer (the same five bytes when it speaks it, otherwise \"embh\" 00, a count and its versions ascending). `offers` is the version a device offers; `afterRefusal` the one it tries once after a refusal (null: it fails with version). Any other first four bytes fail with protocol.",
            "device": {"version1": hex(&device_preamble(1))},
            "machine": {"speaks1": hex(&device_preamble(1)), "refusalSpeaks1": hex(&refusal(&[1])), "refusalSpeaks1And2": hex(&refusal(&[1, 2]))},
            "offers": offers,
            "afterRefusal": refusals,
        }),
    );
}

#[test]
fn handshake_json() {
    let k = keys();
    let mut run = run(&k);
    let hash = run.device.handshake_hash().unwrap();
    let accept = accept_device(&mut run, &k);
    run.device.send(b"GET").unwrap();
    let data = run.device.take_output();
    run.machine.receive(&data, at(TIME)).unwrap();
    assert_eq!(
        run.machine.poll_event(),
        Some(MachineEvent::Data(b"GET".to_vec()))
    );
    let accept_plain = Record::Accept(Accept {
        kind: AcceptKind::Device,
        ticket: Some(ticket(&k)),
        other: Extensions::new(),
    })
    .encode();
    assert_eq!(run.to_machine[1].len(), 2 + 170);
    assert_eq!(run.to_device[0].len(), 5 + 2 + 202);
    check(
        "handshake.json",
        &json!({
            "description": "Generated with snow 0.10: a whole handshake between keys.json's device and machine, byte for byte as the stream carries it, then the first record each way. toMachine[0] is the device's preamble and message 1; toDevice[0] the machine's preamble and message 2; toMachine[1] message 3. Both hellos are as their messages carry them (encrypted). The machine's first record is accept (kind device) with relay ticket of ticket.json; the device's is data \"GET\".",
            "config": config_json(&k),
            "toMachine": run.to_machine.iter().map(|b| hex(b)).collect::<Vec<_>>(),
            "toDevice": run.to_device.iter().map(|b| hex(b)).collect::<Vec<_>>(),
            "machineHello": hex(&machine_static(&k).hello(Extensions::new()).encode()),
            "deviceHello": hex(&device_static(&k).hello(Extensions::new()).encode()),
            "handshakeHash": hex(&hash),
            "firstRecords": {
                "machine": {"plaintext": hex(&accept_plain), "stream": hex(&accept)},
                "device": {"plaintext": hex(&Record::Data(b"GET".to_vec()).encode()), "stream": hex(&data)},
            },
        }),
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one case per refusal, each a few lines"
)]
#[test]
fn handshake_refused_json() {
    let k = keys();
    let mut cases = Vec::new();
    // Device-side cases: the device (keys.json, fixed ephemeral) receives `toDevice`.
    let mut device_case = |name: &str,
                           config: DeviceConfig,
                           to_device: Vec<u8>,
                           expected: DeviceError,
                           error: &str| {
        let mut d = device(&k, config.clone());
        let _ = d.take_output();
        assert_eq!(
            d.receive(&to_device, at(TIME)).unwrap_err().error,
            expected,
            "{name}"
        );
        cases.push(json!({
            "name": name, "side": "device",
            "deviceConfig": {"machineId": config.machine.to_string(), "relayHost": config.relay_host.as_str(), "pinned": config.pinned.map(|key| hex(key.as_bytes()))},
            "toDevice": hex(&to_device), "error": error,
        }));
    };
    let machine_bytes = |config: MachineConfig, hello: Option<Vec<u8>>, from: &[u8]| {
        let mut m = machine(&k, config);
        if let Some(hello) = hello {
            m.set_hello(hello);
        }
        m.receive(from, at(TIME)).unwrap();
        m.take_output()
    };
    let message1 = device(&k, device_config(&k)).take_output();
    let mut changed = message1.clone();
    changed[10] ^= 1;
    let to_device = machine_bytes(machine_config(&k), None, &changed);
    device_case(
        "a changed message 1",
        device_config(&k),
        to_device,
        DeviceError::Handshake,
        "handshake",
    );
    let mut elsewhere = machine_config(&k);
    elsewhere.relay_host = Host::normalize("other.example", Scheme::Https).unwrap();
    let to_device = machine_bytes(elsewhere, None, &message1);
    device_case(
        "another relay domain in the machine's prologue",
        device_config(&k),
        to_device,
        DeviceError::Handshake,
        "handshake",
    );
    let mut other_id = machine_config(&k);
    other_id.machine = k.other.machine_id();
    let to_device = machine_bytes(other_id, None, &message1);
    device_case(
        "another machine id in the machine's prologue",
        device_config(&k),
        to_device,
        DeviceError::Handshake,
        "handshake",
    );
    let mut impostor = machine_config(&k);
    impostor.static_key =
        StaticKey::from_secret(&k.other, Role::Machine, k.machine_static, expires());
    let to_device = machine_bytes(impostor.clone(), None, &message1);
    device_case(
        "an identity key that isn't pinned (and doesn't give the id)",
        device_config(&k),
        to_device.clone(),
        DeviceError::MachineKey,
        "machine-key",
    );
    let mut unpinned = device_config(&k);
    unpinned.pinned = None;
    device_case(
        "an identity key that doesn't give the route's id, before pairing",
        unpinned,
        to_device,
        DeviceError::MachineKey,
        "machine-key",
    );
    let mut bad = machine_static(&k).hello(Extensions::new()).encode();
    bad[60] ^= 1;
    let to_device = machine_bytes(machine_config(&k), Some(bad), &message1);
    device_case(
        "a bad signature",
        device_config(&k),
        to_device,
        DeviceError::Statement { clock: false },
        "statement",
    );
    let mut stale = machine_config(&k);
    stale.static_key = StaticKey::from_secret(
        &k.machine,
        Role::Machine,
        k.machine_static,
        at(TIME - 25 * HOUR),
    );
    let to_device = machine_bytes(stale, None, &message1);
    device_case(
        "an expired statement",
        device_config(&k),
        to_device,
        DeviceError::Statement { clock: true },
        "statement",
    );
    let mut malformed = machine_static(&k).hello(Extensions::new()).encode();
    malformed[104..106].copy_from_slice(&[0, 3]);
    malformed.extend_from_slice(&[0, 1, 0]);
    let to_device = machine_bytes(machine_config(&k), Some(malformed), &message1);
    device_case(
        "a hello with malformed extensions",
        device_config(&k),
        to_device,
        DeviceError::Protocol,
        "protocol",
    );
    let mut oversize = device_preamble(1).to_vec();
    oversize.extend_from_slice(&[0x10, 0x01]);
    device_case(
        "an oversize frame",
        device_config(&k),
        oversize,
        DeviceError::Protocol,
        "protocol",
    );
    // Machine-side cases: the machine (keys.json, fixed ephemeral) receives `toMachine`.
    let mut long = device_preamble(1).to_vec();
    long.extend_from_slice(&[0, 33]);
    long.extend_from_slice(&[9; 33]);
    let mut m = machine(&k, machine_config(&k));
    assert_eq!(m.receive(&long, at(TIME)), Err(MachineError::Cut));
    cases.push(json!({"name": "a message 1 of the wrong length", "side": "machine", "toMachine": hex(&long), "result": "the machine ends the stream, with no record"}));
    let mut plain = machine(&k, machine_config(&k));
    assert_eq!(
        plain.receive(b"GET / HTTP/1.1\r\n\r\n", at(TIME)),
        Err(MachineError::Cut)
    );
    cases.push(json!({"name": "plain HTTP on the stream", "side": "machine", "toMachine": hex(b"GET / HTTP/1.1\r\n\r\n"), "result": "the machine ends the stream, with no record"}));
    check(
        "handshake-refused.json",
        &json!({
            "description": "Each refused handshake and what it gives. A device case: the device started from keys.json (its ephemeral fixed) with deviceConfig receives toDevice (the machine's preamble and message 2, made by a machine with keys.json's ephemeral) and fails with error. A machine case: a machine from keys.json receives toMachine.",
            "config": config_json(&k),
            "cases": cases,
        }),
    );
}

#[expect(
    clippy::too_many_lines,
    reason = "one sequence of records after another"
)]
#[test]
fn records_json() {
    let k = keys();
    let mut sequences = Vec::new();
    let mut run = run(&k);
    let accept = accept_device(&mut run, &k);
    let mut steps = vec![
        json!({"from": "machine", "plaintext": hex(&Record::Accept(Accept { kind: AcceptKind::Device, ticket: Some(ticket(&k)), other: Extensions::new() }).encode()), "stream": hex(&accept), "read": "accept, kind device, with a ticket"}),
    ];
    let from_device = |run: &mut Run, plaintext: Vec<u8>, read: &str| {
        run.device.seal_raw(&plaintext);
        let stream = run.device.take_output();
        run.machine.receive(&stream, at(TIME)).unwrap();
        json!({"from": "device", "plaintext": hex(&plaintext), "stream": hex(&stream), "read": read})
    };
    steps.push(from_device(
        &mut run,
        Record::Data(b"one".to_vec()).encode(),
        "data \"one\"",
    ));
    steps.push(from_device(
        &mut run,
        Record::Ping([7; 8]).encode(),
        "ping; answered with pong",
    ));
    let pong = run.machine.take_output();
    run.device.receive(&pong, at(TIME)).unwrap();
    steps.push(json!({"from": "machine", "plaintext": hex(&Record::Pong([7; 8]).encode()), "stream": hex(&pong), "read": "pong"}));
    steps.push(from_device(
        &mut run,
        Record::Padding.encode_padded(20),
        "padding, ignored",
    ));
    steps.push(from_device(
        &mut run,
        Record::Data(b"two".to_vec()).encode_padded(5),
        "data \"two\" with zero padding",
    ));
    steps.push(from_device(
        &mut run,
        vec![0x90, 0, 2, 1, 2],
        "an unknown type that may be ignored",
    ));
    steps.push(from_device(
        &mut run,
        Record::Rekey.encode(),
        "rekey: both rekey the device's direction",
    ));
    // The last step: seal_raw sent the rekey without rekeying the device's own cipher state.
    sequences.push(json!({"name": "each record type, in one session", "steps": steps}));

    let mut run = self::run(&k);
    let _ = accept_device(&mut run, &k);
    run.device.send(b"before").unwrap();
    let mut before = run.device.take_output();
    run.device.ping([1; 8]).unwrap();
    let pinged = run.device.take_output();
    run.machine.receive(&before, at(TIME)).unwrap();
    run.machine.receive(&pinged, at(TIME)).unwrap();
    run.device.tick(at(TIME + HOUR)).unwrap();
    run.device.send(b"after").unwrap();
    let after = run.device.take_output();
    run.machine.receive(&after, at(TIME)).unwrap();
    before.extend_from_slice(&pinged);
    let mut events = Vec::new();
    while let Some(event) = run.machine.poll_event() {
        events.push(format!("{event:?}"));
    }
    assert_eq!(events.len(), 2, "{events:?}");
    sequences.push(json!({"name": "an hourly rekey, and the records after it", "steps": [
        {"from": "device", "stream": hex(&before), "read": "data \"before\", then ping"},
        {"from": "device", "stream": hex(&after), "read": "rekey, then data \"after\" under the new key"},
    ]}));

    let mut refused = Vec::new();
    for (name, plaintext) in [
        (
            "non-zero padding",
            Record::Data(b"x".to_vec())
                .encode()
                .into_iter()
                .chain([0, 1])
                .collect::<Vec<_>>(),
        ),
        ("an unknown type that must be understood", vec![0x07, 0, 0]),
        (
            "accept from the device",
            Record::Accept(Accept {
                kind: AcceptKind::Device,
                ticket: None,
                other: Extensions::new(),
            })
            .encode(),
        ),
        ("an empty data record", vec![0x02, 0, 0]),
    ] {
        let mut run = self::run(&k);
        let _ = accept_device(&mut run, &k);
        run.device.seal_raw(&plaintext);
        let stream = run.device.take_output();
        assert_eq!(
            run.machine.receive(&stream, at(TIME)),
            Err(MachineError::Protocol),
            "{name}"
        );
        refused.push(json!({"name": name, "plaintext": hex(&plaintext), "stream": hex(&stream), "result": "the machine sends close with protocol and ends the stream"}));
    }
    let mut run = self::run(&k);
    let _ = accept_device(&mut run, &k);
    run.machine.close(CloseCode::Normal, "done");
    let close = run.machine.take_output();
    run.device.receive(&close, at(TIME)).unwrap();
    assert_eq!(
        run.device.poll_event(),
        Some(DeviceEvent::Closed(Close::new(CloseCode::Normal, "done")))
    );
    check(
        "records.json",
        &json!({
            "description": "Records after handshake.json's handshake (each sequence starts from it, with accept as handshake.json's first machine record). `stream` is the bytes the receiver reads; `plaintext` the record before sealing. `refused` records, each sent right after accept, make the machine close with protocol. `close` is the machine's close (normal, \"done\") right after accept.",
            "config": config_json(&k),
            "sequences": sequences,
            "refused": refused,
            "close": {"plaintext": hex(&Record::Close(Close::new(CloseCode::Normal, "done")).encode()), "stream": hex(&close)},
        }),
    );
}

#[test]
fn early_data_json() {
    let k = keys();
    let mut cases = Vec::new();
    // At the budget: data records of 8,192 bytes of frames in all, after message 3.
    for (name, decision, budget) in [
        (
            "early data at 8,192 bytes, taken after accept",
            Decision::Accept {
                kind: AcceptKind::Device,
                ticket: None,
            },
            8192,
        ),
        (
            "dropped unread when the machine answers busy",
            Decision::Refuse(CloseCode::Busy),
            400,
        ),
        (
            "dropped unread in a pairing session",
            Decision::Accept {
                kind: AcceptKind::Pairing,
                ticket: None,
            },
            400,
        ),
    ] {
        let mut d = device(&k, device_config(&k));
        let mut m = machine(&k, machine_config(&k));
        m.receive(&d.take_output(), at(TIME)).unwrap();
        d.receive(&m.take_output(), at(TIME)).unwrap();
        // Frames of 2 + 3 + n + 16 bytes; 8,192 = 2 frames of 4,096.
        let each = budget / 2 - 21;
        d.send(&vec![0x61; each]).unwrap();
        d.send(&vec![0x62; each]).unwrap();
        let stream = d.take_output();
        assert_eq!(stream.len(), 172 + budget);
        m.receive(&stream, at(TIME)).unwrap();
        assert!(matches!(m.poll_event(), Some(MachineEvent::Hello { .. })));
        m.decide(decision).unwrap();
        let mut taken = 0;
        while let Some(event) = m.poll_event() {
            if let MachineEvent::Data(bytes) = event {
                taken += bytes.len();
            }
        }
        let expect = if matches!(
            decision,
            Decision::Accept {
                kind: AcceptKind::Device,
                ..
            }
        ) {
            2 * each
        } else {
            0
        };
        assert_eq!(taken, expect, "{name}");
        cases.push(json!({"name": name, "toMachine": hex(&stream), "decision": format!("{decision:?}"), "dataTaken": taken}));
    }
    // Over the budget: one byte more of frames before accept is protocol.
    let mut d = device(&k, device_config(&k));
    let mut m = machine(&k, machine_config(&k));
    m.receive(&d.take_output(), at(TIME)).unwrap();
    d.receive(&m.take_output(), at(TIME)).unwrap();
    let message3 = d.take_output();
    d.seal_raw(&Record::Data(vec![0x61; 4096 - 21]).encode());
    d.seal_raw(&Record::Data(vec![0x62; 4096 - 20]).encode());
    let mut stream = message3;
    stream.extend(d.take_output());
    assert_eq!(m.receive(&stream, at(TIME)), Err(MachineError::Protocol));
    cases.push(json!({"name": "early data over 8,192 bytes", "toMachine": hex(&stream), "result": "the machine sends close with protocol and ends the stream"}));
    check(
        "early-data.json",
        &json!({
            "description": "Early data (docs/sealed.md): records the device sends right after message 3, before it has read accept, at most 8,192 bytes of frames. toMachine is message 1's preamble and frame already read, then message 3 and the early records; the machine holds them unread until it decides: a device session takes them, busy and pairing drop them; over the budget is protocol.",
            "config": config_json(&k),
            "cases": cases,
        }),
    );
}

/// A yamux frame header (version 0): type, flags, stream id, length.
fn yamux(kind: u8, flags: u16, stream: u32, body: &[u8]) -> Vec<u8> {
    let mut out = vec![0, kind];
    out.extend_from_slice(&flags.to_be_bytes());
    out.extend_from_slice(&stream.to_be_bytes());
    out.extend_from_slice(&u32::try_from(body.len()).unwrap().to_be_bytes());
    out.extend_from_slice(body);
    out
}

#[test]
fn inner_json() {
    let k = keys();
    let mut run = run(&k);
    let _ = accept_device(&mut run, &k);
    let request = format!(
        "GET /api/state HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer access-token-for-tests\r\nConnection: close\r\n\r\n",
        k.machine.machine_id()
    );
    let answer = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}";
    // SYN on stream 1 with the request, then FIN; the answer with ACK, then FIN.
    let to_machine = [yamux(0, 0x1, 1, request.as_bytes()), yamux(0, 0x4, 1, &[])].concat();
    let to_device = [yamux(0, 0x2, 1, answer), yamux(0, 0x4, 1, &[])].concat();
    run.device.send(&to_machine).unwrap();
    let device_stream = run.device.take_output();
    run.machine.receive(&device_stream, at(TIME)).unwrap();
    assert_eq!(
        run.machine.poll_event(),
        Some(MachineEvent::Data(to_machine.clone()))
    );
    run.machine.send(&to_device).unwrap();
    let machine_stream = run.machine.take_output();
    run.device.receive(&machine_stream, at(TIME)).unwrap();
    assert_eq!(
        run.device.poll_event(),
        Some(DeviceEvent::Data(to_device.clone()))
    );
    check(
        "inner.json",
        &json!({
            "description": "An inner yamux stream (version 0, the device the client: odd ids) carrying one GET /api/state with Connection: close and its answer, as data records after handshake.json's accept. yamux frames are a 12-byte header (version, type 0 data, flags SYN 1 / ACK 2 / FIN 4, stream id, length) and the body. `inner` is the inner stream's bytes; `stream` the records carrying them.",
            "config": config_json(&k),
            "device": {"request": request, "inner": hex(&to_machine), "stream": hex(&device_stream)},
            "machine": {"answer": String::from_utf8_lossy(answer), "inner": hex(&to_device), "stream": hex(&machine_stream)},
        }),
    );
}

const DRAFT_PRS: &[u8] = b"Password";

#[test]
fn cpace_draft_json() {
    let ci = unhex("0b415f696e69746961746f720b425f726573706f6e646572");
    let sid = unhex("7e4b4791d6a8ef019b936c79fb7f2c57");
    let g = generator(DRAFT_PRS, &ci, &sid).unwrap();
    let ya = Option::<Scalar>::from(Scalar::from_canonical_bytes(arr(
        "da3d23700a9e5699258aef94dc060dfda5ebb61f02a5ea77fad53f4ff0976d08",
    )))
    .unwrap();
    let yb = Option::<Scalar>::from(Scalar::from_canonical_bytes(arr(
        "d2316b454718c35362d83d69df6320f38578ed5984651435e2949762d900b80d",
    )))
    .unwrap();
    let share_a = share(&ya, &g);
    let share_b = share(&yb, &g);
    let k = scalar_mult_vfy(&ya, &share_b);
    let key = isk(&sid, &k, &share_a, b"ADa", &share_b, b"ADb");
    let s = Option::<Scalar>::from(Scalar::from_canonical_bytes(arr(
        "7cd0e075fa7955ba52c02759a6c90dbbfc10e6d40aea8d283e407d88cf538a05",
    )))
    .unwrap();
    let x = arr("2c3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c");
    check(
        "cpace-draft.json",
        &json!({
            "description": "draft-irtf-cfrg-cpace-21, appendix B.3 (ristretto255, SHA-512): the generator, both shares, K and the initiator-responder ISK, and scalar_mult_vfy's valid and invalid inputs (an invalid one gives the identity, 32 zero bytes, and aborts).",
            "DSI": hex(DSI),
            "PRS": hex(DRAFT_PRS),
            "CI": hex(&ci),
            "sid": hex(&sid),
            "generatorString": hex(&generator_string(DRAFT_PRS, &ci, &sid)),
            "g": hex(&g.compress().to_bytes()),
            "ya": hex(ya.as_bytes()), "ADa": hex(b"ADa"), "Ya": hex(&share_a),
            "yb": hex(yb.as_bytes()), "ADb": hex(b"ADb"), "Yb": hex(&share_b),
            "K": hex(&k),
            "ISK_IR": hex(&key[..]),
            "scalarMultVfy": {
                "s": hex(s.as_bytes()),
                "valid": {"X": hex(&x), "result": hex(&scalar_mult_vfy(&s, &x))},
                "invalid": [
                    {"X": "2b3c6b8c4f3800e7aef6864025b4ed79bd599117e427c41bd47d93d654b4a51c", "result": hex(&[0; 32])},
                    {"X": hex(&[0; 32]), "result": hex(&[0; 32])},
                ],
            },
        }),
    );
}

fn fixed_scalars(label: &str) -> [Scalar; 4] {
    std::array::from_fn(|slot| scalar_from_bytes(sha(&format!("{label} {slot}"))).unwrap())
}

#[test]
fn cpace_json() {
    let k = keys();
    let id = k.machine.machine_id();
    let sid = sha("opensecond test vector handshake hash");
    let ci = sealed_pair_channel(&id);
    let code = CodeHash::of_typed("abcd-efgh");
    let filler = sha("opensecond test vector filler password");
    let device_scalars = fixed_scalars("opensecond test vector device scalar");
    let machine_scalars = fixed_scalars("opensecond test vector machine scalar");
    let mut slots = Vec::new();
    for (slot, prs) in [(0_usize, *code.as_bytes()), (1, filler)] {
        let g_device = generator(code.as_bytes(), &ci, &sid).unwrap();
        let g_machine = generator(&prs, &ci, &sid).unwrap();
        let ya = share(&device_scalars[slot], &g_device);
        let yb = share(&machine_scalars[slot], &g_machine);
        let k_machine = scalar_mult_vfy(&machine_scalars[slot], &ya);
        let k_device = scalar_mult_vfy(&device_scalars[slot], &yb);
        let ad = [u8::try_from(slot).unwrap()];
        let isk_machine = isk(&sid, &k_machine, &ya, &ad, &yb, &ad);
        slots.push(json!({
            "slot": slot,
            "machinePRS": hex(&prs),
            "why": if slot == 0 { "the device's code" } else { "a slot without a code: a fixed random PRS (32 fresh random bytes in a real attempt)" },
            "generatorString": hex(&generator_string(&prs, &ci, &sid)),
            "generatorStringHash": hex(&Sha512Digest::digest(generator_string(&prs, &ci, &sid))),
            "g": hex(&g_machine.compress().to_bytes()),
            "ya": hex(device_scalars[slot].as_bytes()), "Ya": hex(&ya),
            "yb": hex(machine_scalars[slot].as_bytes()), "Yb": hex(&yb),
            "machineK": hex(&k_machine), "deviceK": hex(&k_device),
            "machineISK": hex(&isk_machine[..]),
            "machineConfirm": hex(&crate::cpace::confirm_tag(&isk_machine, &sealed_confirm(Role::Machine, ad[0], &sid))),
            "deviceConfirmInput": hex(&sealed_confirm(Role::Device, ad[0], &sid)),
        }));
        if slot == 0 {
            assert_eq!(k_machine, k_device);
        } else {
            assert_ne!(k_machine, k_device);
        }
    }
    check(
        "cpace.json",
        &json!({
            "description": "CPace as sealed pairing runs it (docs/sealed.md): PRS = SHA-256 of the normalised code (ABCDEFGH for abcd-efgh), CI = statement(\"opensecond sealed pair v1\", [machine id]), sid = the handshake hash, ADa = ADb = the slot's byte, scalars fixed. The device uses its code's PRS in every slot; slot 0's machine PRS is that code, slot 1's a filler, so only slot 0's K agrees.",
            "code": "abcd-efgh",
            "PRS": hex(code.as_bytes()),
            "machineId": id.to_string(),
            "CI": hex(&ci),
            "sid": hex(&sid),
            "slots": slots,
        }),
    );
}

#[test]
fn pairing_json() {
    let k = keys();
    let id = k.machine.machine_id();
    let sid = sha("opensecond test vector handshake hash");
    let codes: Vec<CodeHash> = [
        "QRST-UVWX",
        "ABCD-EFGH",
        "JKLM-NPQR",
        "MNPQ-RSTU",
        "WXYZ-2345",
    ]
    .iter()
    .map(|code| CodeHash::of_typed(code))
    .collect();
    let fillers: [[u8; 32]; 4] =
        std::array::from_fn(|slot| sha(&format!("opensecond test vector filler password {slot}")));
    let attempt = |typed: &str, outstanding: &[CodeHash]| {
        let (device, shares) = DevicePairing::start_with(
            &id,
            sid,
            &CodeHash::of_typed(typed),
            fixed_scalars("opensecond test vector device scalar"),
        )
        .unwrap();
        let (machine, answer) = MachinePairing::answer_with(
            &id,
            sid,
            &shares,
            outstanding,
            fixed_scalars("opensecond test vector machine scalar"),
            fillers,
        )
        .unwrap();
        (device, machine, shares, answer)
    };
    let b64 = |bytes: &[u8; 32]| opensecond_identity::Base64Bytes::new(*bytes).to_string();
    let mut cases = Vec::new();
    // The right code, the second newest of two outstanding.
    let (device, machine, shares, answer) = attempt("abcd efgh", &codes[..2]);
    let (slot, confirm) = device.finish(&answer.shares, &answer.confirms).unwrap();
    assert_eq!(slot, 1);
    assert!(machine.check(slot, &confirm));
    let mut changed = confirm;
    changed[0] ^= 1;
    assert!(!machine.check(slot, &changed));
    let start = json!({"shares": shares.iter().map(b64).collect::<Vec<_>>()});
    let start_answer = json!({"ok": true, "status": 200, "shares": answer.shares.iter().map(b64).collect::<Vec<_>>(), "confirms": answer.confirms.iter().map(b64).collect::<Vec<_>>()});
    let finish = json!({"slot": slot, "confirm": b64(&confirm), "install": "zr-0123456789abcdef", "name": "OpenSecond on linux", "model": "linux"});
    cases.push(json!({"name": "the right code", "typed": "abcd efgh", "outstanding": ["QRST-UVWX", "ABCD-EFGH"], "start": start, "startAnswer": start_answer, "finish": finish, "finishStatus": 200}));
    cases.push(json!({"name": "a changed tag", "typed": "abcd efgh", "outstanding": ["QRST-UVWX", "ABCD-EFGH"], "finish": dict_with(&finish, "confirm", &b64(&changed)), "finishStatus": 401, "error": "That code isn't right. Check it, or make a new one."}));
    let (device, _, _, answer) = attempt("abcd-efgj", &codes[..2]);
    assert!(device.finish(&answer.shares, &answer.confirms).is_err());
    cases.push(json!({"name": "a wrong code", "typed": "abcd-efgj", "outstanding": ["QRST-UVWX", "ABCD-EFGH"], "startAnswer": {"shares": answer.shares.iter().map(b64).collect::<Vec<_>>(), "confirms": answer.confirms.iter().map(b64).collect::<Vec<_>>()}, "deviceResult": "no slot's tag verifies: \"That code isn't right. Check it, or make a new one.\", and nothing more is sent"}));
    // Five outstanding, newest first: the fifth (oldest) gets no slot.
    let (device, _, _, answer) = attempt("WXYZ-2345", &codes);
    assert!(device.finish(&answer.shares, &answer.confirms).is_err());
    cases.push(json!({"name": "five codes outstanding: the oldest can't pair", "typed": "WXYZ-2345", "outstanding": ["QRST-UVWX", "ABCD-EFGH", "JKLM-NPQR", "MNPQ-RSTU", "WXYZ-2345"], "deviceResult": "no slot's tag verifies"}));
    check(
        "pairing.json",
        &json!({
            "description": "Sealed pairing's start and finish (docs/sealed.md), in the session whose handshake hash is cpace.json's sid, for keys.json's machine, with fixed scalars (cpace.json's labels) and fillers. outstanding lists the machine's codes newest first: slots 0 upwards. The rules the machine applies around them (counted from start, 10 s for start, 120 s in all, no code outstanding gives not-paired before any start, a code used meanwhile gives 401 with pairing's own sentence, a second start or a slot outside 0 to 3 gives 400, the session after a 200 is the new row's device session with a ticket) are cases of the server's own tests.",
            "machineId": id.to_string(),
            "sid": hex(&sid),
            "cases": cases,
            "afterPairing": {"answer": "AuthReply with machine and ticket (../connect.json's pairSealedAnswer)", "mark": "device", "session": "a device session for the new row"},
        }),
    );
}

fn dict_with(value: &Value, key: &str, text: &str) -> Value {
    let mut value = value.clone();
    value[key] = Value::String(text.to_owned());
    value
}

#[test]
fn ticket_json() {
    let k = keys();
    let ticket = ticket(&k);
    let statement = RelayTicketStatement::new(
        k.machine.machine_id(),
        DOMAIN.parse().unwrap(),
        ticket.id,
        ticket.expires,
    );
    let accept = Record::Accept(Accept {
        kind: AcceptKind::Device,
        ticket: Some(ticket),
        other: Extensions::new(),
    })
    .encode();
    assert_eq!(accept.len(), 98);
    let verdict = |machine: &MachineId, domain: &str, signature: opensecond_identity::Signature| {
        let statement =
            RelayTicketStatement::new(*machine, domain.parse().unwrap(), ticket.id, ticket.expires);
        k.machine
            .public_key()
            .verify(&statement, &signature)
            .is_ok()
    };
    let mut bad = ticket.signature.to_bytes();
    bad[0] ^= 1;
    let bad = opensecond_identity::Signature::from_bytes(&bad);
    assert!(verdict(&k.machine.machine_id(), DOMAIN, ticket.signature));
    assert!(!verdict(&k.other.machine_id(), DOMAIN, ticket.signature));
    assert!(!verdict(
        &k.machine.machine_id(),
        "other.example",
        ticket.signature
    ));
    assert!(!verdict(&k.machine.machine_id(), DOMAIN, bad));
    check(
        "ticket.json",
        &json!({
            "description": "A relay ticket (docs/sealed.md, Relay tickets): statement(\"opensecond relay ticket v1\", [machine id, relay domain, ticket id, expires]) signed by keys.json's machine, its accept extension (type 0x0001: id, expires as u64, signature; 88 bytes) and the 98-byte accept plaintext of a device session carrying it. `relayChecks` are the relay's: the statement over the id in the path and its own domain, against the key the uplink authenticated; expired (now at or after expires) or retired tickets count as none.",
            "machineId": k.machine.machine_id().to_string(),
            "relayDomain": DOMAIN,
            "ticket": {"id": ticket.id.to_string(), "expires": ticket.expires.get(), "signature": ticket.signature.to_string()},
            "statement": hex(&statement.to_bytes()),
            "extension": hex(&ticket.to_bytes()),
            "acceptPlaintext": hex(&accept),
            "relayChecks": [
                {"name": "valid", "pathMachineId": k.machine.machine_id().to_string(), "relayDomain": DOMAIN, "now": TIME, "retired": false, "signature": ticket.signature.to_string(), "counts": true},
                {"name": "another machine", "pathMachineId": k.other.machine_id().to_string(), "relayDomain": DOMAIN, "now": TIME, "retired": false, "signature": ticket.signature.to_string(), "counts": false},
                {"name": "another relay domain", "pathMachineId": k.machine.machine_id().to_string(), "relayDomain": "other.example", "now": TIME, "retired": false, "signature": ticket.signature.to_string(), "counts": false},
                {"name": "expired", "pathMachineId": k.machine.machine_id().to_string(), "relayDomain": DOMAIN, "now": ticket.expires.get(), "retired": false, "signature": ticket.signature.to_string(), "counts": false},
                {"name": "a bad signature", "pathMachineId": k.machine.machine_id().to_string(), "relayDomain": DOMAIN, "now": TIME, "retired": false, "signature": bad.to_string(), "counts": false},
                {"name": "retired", "pathMachineId": k.machine.machine_id().to_string(), "relayDomain": DOMAIN, "now": TIME, "retired": true, "signature": ticket.signature.to_string(), "counts": false},
            ],
        }),
    );
}

#[test]
fn sessions_json() {
    // The decision table of message 3 (docs/sealed.md): pure rules, applied by the server.
    let cases = json!([
        {"keyOnRow": true, "rowSessions": 3, "machineSessions": 255, "codeOutstanding": false, "pairingSessions": 0, "sends": "accept device", "mark": "device"},
        {"keyOnRow": true, "rowSessions": 4, "machineSessions": 10, "codeOutstanding": false, "pairingSessions": 0, "sends": "close busy", "mark": "declined"},
        {"keyOnRow": true, "rowSessions": 0, "machineSessions": 256, "codeOutstanding": false, "pairingSessions": 0, "sends": "close busy", "mark": "declined"},
        {"keyOnRow": false, "rowSessions": 0, "machineSessions": 10, "codeOutstanding": true, "pairingSessions": 3, "sends": "accept pairing", "mark": "pairing"},
        {"keyOnRow": false, "rowSessions": 0, "machineSessions": 10, "codeOutstanding": true, "pairingSessions": 4, "sends": "close busy", "mark": "declined"},
        {"keyOnRow": false, "rowSessions": 0, "machineSessions": 10, "codeOutstanding": false, "pairingSessions": 0, "sends": "close not-paired", "mark": null},
    ]);
    check(
        "sessions.json",
        &json!({
            "description": "The machine's decisions after message 3 (docs/sealed.md): by whether the device's key is on an active row, that row's open sessions (at most 4), the machine's (at most 256), whether a pairing code is outstanding and the open pairing sessions (at most 4); what it sends and the mark it sends the relay first (null: none). `rules` are the session rules the server's tests check.",
            "decisions": cases,
            "rules": [
                "signing a row out, its lapsing after 14 days unseen, or its replacement by pairing again clears its key and closes its sessions with signed-out (2) at once",
                "in a device session, a request whose access token belongs to another row gets 401 with signIn",
                "a pairing session serves only POST /api/auth/pair/sealed/start and /finish; every other route gets 401 with signIn, the probe included",
                "a device holding tokens that gets accept with kind pairing, or close with not-paired, sends no token in that session, closes it with normal and treats the relay route as unavailable until it pairs again",
            ],
        }),
    );
}

#[test]
#[expect(
    clippy::too_many_lines,
    reason = "generates and verifies the full cross-language Noise_IK golden vector fixture"
)]
fn noise_ik_json() {
    let k = keys();
    let machine_static_key = machine_static(&k);
    let device_static_key = device_static(&k);
    let pinned_static = *machine_static_key.public();
    let prologue = sealed_prologue(&k.machine.machine_id(), &relay_host());
    let early_data = b"GET /api/sync?since=42 HTTP/1.1\r\nHost: test\r\n\r\n".to_vec();
    let dev_eph = sha("device ephemeral ik");
    let mach_eph = sha("machine ephemeral ik");

    let run_ik = |client_time_ms: u64,
                  early: Vec<u8>,
                  eph: [u8; 32],
                  remote_static: [u8; 32],
                  cache: &crate::SharedReplayCache| {
        let mut device = Device::start_ik(
            crate::IkDeviceConfig {
                base: DeviceConfig {
                    static_key: device_static_key.clone(),
                    machine: k.machine.machine_id(),
                    relay_host: relay_host(),
                    pinned: Some(k.machine.public_key()),
                    version: crate::preamble::VERSION_IK,
                },
                remote_static,
                early_data: early,
            },
            at(client_time_ms),
            Some(&eph),
        )
        .unwrap();
        let flight1 = device.take_output();
        let mut machine = Machine::start_with_replay(
            MachineConfig {
                static_key: machine_static_key.clone(),
                machine: k.machine.machine_id(),
                relay_host: relay_host(),
                speaks: crate::preamble::SPEAKS.to_vec(),
            },
            Some(cache.clone()),
            Some(mach_eph),
        );
        let received = machine.receive(&flight1, at(TIME));
        (device, machine, flight1, received)
    };

    let cache = crate::SharedReplayCache::default();
    let (mut device, mut machine, flight1, received) =
        run_ik(TIME, early_data.clone(), dev_eph, pinned_static, &cache);
    assert_eq!(received, Ok(()));
    assert!(matches!(
        machine.poll_event(),
        Some(MachineEvent::Hello { device, .. }) if device == k.device.public_key()
    ));
    machine
        .decide(Decision::Accept {
            kind: AcceptKind::Device,
            ticket: None,
        })
        .unwrap();
    assert_eq!(
        machine.poll_event(),
        Some(MachineEvent::EarlyData0Rtt {
            data: early_data.clone(),
            rejected: None,
        })
    );
    let flight2_and_accept = machine.take_output();
    let f2_len = usize::from(u16::from_be_bytes([
        flight2_and_accept[5],
        flight2_and_accept[6],
    ]));
    let flight2 = flight2_and_accept[..7 + f2_len].to_vec();
    let accept_record = flight2_and_accept[7 + f2_len..].to_vec();

    device.receive(&flight2_and_accept, at(TIME)).unwrap();
    let handshake_hash = device.handshake_hash().unwrap();
    assert_eq!(machine.handshake_hash(), Some(handshake_hash));
    assert!(matches!(
        device.poll_event(),
        Some(DeviceEvent::Accepted {
            kind: AcceptKind::Device,
            ticket: None
        })
    ));
    assert!(!device.has_output());

    let d2m_plain = b"hello from ik device";
    device.send(d2m_plain).unwrap();
    let d2m_wire = device.take_output();
    machine.receive(&d2m_wire, at(TIME)).unwrap();
    assert_eq!(
        machine.poll_event(),
        Some(MachineEvent::Data(d2m_plain.to_vec()))
    );

    let m2d_plain = b"hello from ik machine";
    machine.send(m2d_plain).unwrap();
    let m2d_wire = machine.take_output();
    device.receive(&m2d_wire, at(TIME)).unwrap();
    assert_eq!(
        device.poll_event(),
        Some(DeviceEvent::Data(m2d_plain.to_vec()))
    );

    // Negative vectors.
    let mut replay_machine = Machine::start_with_replay(
        MachineConfig {
            static_key: machine_static_key.clone(),
            machine: k.machine.machine_id(),
            relay_host: relay_host(),
            speaks: crate::preamble::SPEAKS.to_vec(),
        },
        Some(cache.clone()),
        Some(mach_eph),
    );
    replay_machine.receive(&flight1, at(TIME)).unwrap();
    replay_machine
        .decide(Decision::Accept {
            kind: AcceptKind::Device,
            ticket: None,
        })
        .unwrap();
    assert!(matches!(
        replay_machine.poll_event(),
        Some(MachineEvent::Hello { .. })
    ));
    assert!(matches!(
        replay_machine.poll_event(),
        Some(MachineEvent::EarlyData0Rtt {
            rejected: Some(crate::ReplayRejection::ReplayedEphemeral),
            ..
        })
    ));

    let (_, _, expired_flight1, expired_res) = run_ik(
        TIME - 60_000,
        Vec::new(),
        sha("dev eph expired"),
        pinned_static,
        &cache,
    );
    assert_eq!(
        expired_res,
        Err(MachineError::Replay(
            crate::ReplayRejection::TimestampExpired
        ))
    );
    let (_, _, future_flight1, future_res) = run_ik(
        TIME + 60_000,
        Vec::new(),
        sha("dev eph future"),
        pinned_static,
        &cache,
    );
    assert_eq!(
        future_res,
        Err(MachineError::Replay(
            crate::ReplayRejection::TimestampInFuture
        ))
    );
    let wrong_static_key =
        StaticKey::from_secret(&k.other, Role::Machine, sha("wrong static ik"), at(TIME));
    let wrong_static = *wrong_static_key.public();
    let (_, _, wrong_flight1, wrong_res) =
        run_ik(TIME, Vec::new(), sha("dev eph wrong"), wrong_static, &cache);
    assert_eq!(wrong_res, Err(MachineError::Cut));

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/noise-ik.json");
    let value = json!({
        "description": "Noise_IK_25519_ChaChaPoly_SHA256 (version 2) cross-language golden vectors for Rust and TypeScript, including 0-RTT early data and negative replay/window/static-key checks.",
        "protocol": crate::PROTOCOL_IK,
        "version": crate::preamble::VERSION_IK,
        "timeMs": TIME,
        "relayDomain": DOMAIN,
        "machineId": k.machine.machine_id().to_string(),
        "machineIdentitySeed": hex(k.machine.to_bytes().as_slice()),
        "machineIdentityPublic": hex(k.machine.public_key().as_bytes()),
        "machineStaticScalar": hex(machine_static_key.secret()),
        "machineStaticPublic": hex(machine_static_key.public()),
        "machineStaticExpires": machine_static_key.expires().get(),
        "machineStaticSignature": hex(&machine_static_key.hello(Extensions::new()).signature.to_bytes()),
        "machineEphemeralScalar": hex(&mach_eph),
        "deviceIdentitySeed": hex(k.device.to_bytes().as_slice()),
        "deviceIdentityPublic": hex(k.device.public_key().as_bytes()),
        "deviceStaticScalar": hex(device_static_key.secret()),
        "deviceStaticPublic": hex(device_static_key.public()),
        "deviceStaticExpires": device_static_key.expires().get(),
        "deviceStaticSignature": hex(&device_static_key.hello(Extensions::new()).signature.to_bytes()),
        "deviceEphemeralScalar": hex(&dev_eph),
        "prologue": hex(&prologue),
        "earlyData": hex(&early_data),
        "flight1": hex(&flight1),
        "flight2": hex(&flight2),
        "acceptRecord": hex(&accept_record),
        "handshakeHash": hex(&handshake_hash),
        "postHandshakeDeviceToMachine": {
            "plaintext": hex(d2m_plain),
            "wire": hex(&d2m_wire),
        },
        "postHandshakeMachineToDevice": {
            "plaintext": hex(m2d_plain),
            "wire": hex(&m2d_wire),
        },
        "negative": {
            "replayedFlight1": hex(&flight1),
            "expiredTimestampMs": TIME - 60_000,
            "expiredTimestampFlight1": hex(&expired_flight1),
            "futureTimestampMs": TIME + 60_000,
            "futureTimestampFlight1": hex(&future_flight1),
            "wrongPinnedStaticPublic": hex(&wrong_static),
            "wrongPinnedStaticFlight1": hex(&wrong_flight1),
        }
    });
    let text = serde_json::to_string_pretty(&sorted(&value)).unwrap() + "\n";
    if std::env::var_os("OPENSECOND_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, text).unwrap();
        return;
    }
    let committed = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("noise-ik.json is missing: run with OPENSECOND_BLESS=1"));
    assert_eq!(
        committed.replace("\r\n", "\n"),
        text,
        "noise-ik.json drifted from Rust; run with OPENSECOND_BLESS=1 if intended"
    );
}
