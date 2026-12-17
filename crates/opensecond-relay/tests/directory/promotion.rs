//! Primary promotion, old-primary demotion, split-brain protection, and handover verification.
#![expect(
    clippy::unwrap_used,
    reason = "integration tests assert explicit HTTP status codes and payloads"
)]

use opensecond_api::directory::{
    MachineList, MachineRole, PrimaryHandoverRecord, PromoteRequest, PromoteResponse,
};
use opensecond_identity::{KeyHandoverStatement, MachineName, Role, SecretKey, UnixMillis};
use serde_json::{Value, json};

use crate::support::{
    ACCOUNT, Answer, Harness, RELAY, VECTOR_TIME, joining, link, machine, machine_id,
};

fn sign_promote(
    old_seed: u8,
    new_seed: u8,
    new_name: &str,
    relay: &str,
    time_ms: u64,
) -> PromoteRequest {
    let old_key = machine(old_seed);
    let new_key = machine(new_seed);
    PromoteRequest::sign(
        &old_key,
        &new_key,
        MachineName::cut(new_name).unwrap(),
        relay.parse().unwrap(),
        UnixMillis::new(time_ms).unwrap(),
    )
}

async fn post_promote(harness: &Harness, token: Option<&str>, body: &Value) -> Answer {
    let mut req = harness
        .http
        .post(harness.url("/v1/machines/promote"))
        .header("content-type", "application/json")
        .body(body.to_string());
    if let Some(bearer) = token {
        req = req.bearer_auth(bearer);
    }
    Answer::of(req.send().await.unwrap()).await
}

async fn get_handover(harness: &Harness, id: &str) -> Answer {
    Answer::of(
        harness
            .http
            .get(harness.url(&format!("/v1/machines/{id}/handover")))
            .send()
            .await
            .unwrap(),
    )
    .await
}

#[tokio::test]
async fn promotion_demotes_old_primary_reassigns_devices_and_publishes_verifiable_handover() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));

    // Link an outgoing primary (legacy `home` or explicit `primary`) and a joined device.
    let mut primary_link = link(1, ACCOUNT, VECTOR_TIME);
    primary_link["role"] = Value::from("primary");
    assert_eq!(harness.link(&token, &primary_link).await.status, 200);
    assert_eq!(
        harness
            .link(&token, &joining(2, ACCOUNT, VECTOR_TIME + 1, 1))
            .await
            .status,
        200
    );

    // Promote machine 3 to primary (without bearer token: dual key signatures authorize cutover).
    let req = sign_promote(1, 3, "Primary VPS", RELAY, VECTOR_TIME + 10);
    let answer = post_promote(&harness, None, &serde_json::to_value(&req).unwrap()).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let promoted: PromoteResponse = serde_json::from_value(answer.body).unwrap();
    assert_eq!(promoted.primary.machine.id().to_string(), machine_id(3));
    assert_eq!(promoted.primary.role, MachineRole::Primary);
    assert_eq!(promoted.primary.home_machine_id, None);
    assert_eq!(promoted.demoted.machine.id().to_string(), machine_id(1));
    assert_eq!(promoted.demoted.role, MachineRole::Runner);
    assert_eq!(
        promoted
            .demoted
            .home_machine_id
            .as_ref()
            .map(ToString::to_string),
        Some(machine_id(3))
    );
    assert_eq!(promoted.reassigned_devices, 1);
    promoted.handover.verify().unwrap();

    // Directory listing shows one primary, one demoted runner, and the reassigned device.
    let listed: MachineList = serde_json::from_value(harness.list(&token).await.body).unwrap();
    let find = |seed: u8| {
        listed
            .machines
            .iter()
            .find(|m| m.machine.id().to_string() == machine_id(seed))
            .unwrap()
    };
    assert_eq!(find(3).role, MachineRole::Primary);
    assert_eq!(find(3).home_machine_id, None);
    assert_eq!(find(1).role, MachineRole::Runner);
    assert_eq!(
        find(1).home_machine_id.as_ref().map(ToString::to_string),
        Some(machine_id(3))
    );
    assert_eq!(find(2).role, MachineRole::Device);
    assert_eq!(
        find(2).home_machine_id.as_ref().map(ToString::to_string),
        Some(machine_id(3))
    );

    // Public handover lookup returns the same verified dual-signed handover record.
    let handover_answer = get_handover(&harness, &machine_id(1)).await;
    assert_eq!(handover_answer.status, 200, "{handover_answer:?}");
    let record: PrimaryHandoverRecord = serde_json::from_value(handover_answer.body).unwrap();
    record.verify().unwrap();
    assert_eq!(record.old_machine_id.to_string(), machine_id(1));
    assert_eq!(record.new_machine_id.to_string(), machine_id(3));
    assert_eq!(
        record.new_relay_url,
        format!("wss://{RELAY}/v1/sealed/{}", machine_id(3))
    );
}

#[tokio::test]
async fn promotion_with_bearer_token_succeeds_from_prelinked_runner() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));

    // Old primary linked as default `home`; new machine pre-linked as a `runner`.
    assert_eq!(
        harness
            .link(&token, &link(1, ACCOUNT, VECTOR_TIME))
            .await
            .status,
        200
    );
    let mut runner_link = link(4, ACCOUNT, VECTOR_TIME + 1);
    runner_link["role"] = Value::from("runner");
    runner_link["homeMachineId"] = Value::from(machine_id(1));
    assert_eq!(harness.link(&token, &runner_link).await.status, 200);

    let req = sign_promote(1, 4, "Standby Promoted", RELAY, VECTOR_TIME + 20);
    let answer = post_promote(&harness, Some(&token), &serde_json::to_value(&req).unwrap()).await;
    assert_eq!(answer.status, 200, "{answer:?}");
    let promoted: PromoteResponse = serde_json::from_value(answer.body).unwrap();
    assert_eq!(promoted.primary.role, MachineRole::Primary);
    assert_eq!(promoted.primary.name.as_str(), "Standby Promoted");
    assert_eq!(promoted.demoted.role, MachineRole::Runner);
    assert_eq!(
        promoted
            .demoted
            .home_machine_id
            .as_ref()
            .map(ToString::to_string),
        Some(machine_id(4))
    );
}

#[tokio::test]
async fn split_brain_is_prevented_across_linking_demoted_sources_and_concurrent_races() {
    let harness = Harness::start().await;
    let token = harness.session(ACCOUNT, &json!({}));

    // Link machine 1 as `primary`. Linking machine 2 as another `primary` must fail.
    let mut primary_one = link(1, ACCOUNT, VECTOR_TIME);
    primary_one["role"] = Value::from("primary");
    assert_eq!(harness.link(&token, &primary_one).await.status, 200);

    let mut primary_two = link(2, ACCOUNT, VECTOR_TIME + 1);
    primary_two["role"] = Value::from("primary");
    harness
        .link(&token, &primary_two)
        .await
        .refused(409, "primary-conflict");

    // Concurrent promotion race from machine 1 to machine 3 vs machine 4: only one wins.
    let req_a =
        serde_json::to_value(sign_promote(1, 3, "Candidate A", RELAY, VECTOR_TIME + 10)).unwrap();
    let req_b =
        serde_json::to_value(sign_promote(1, 4, "Candidate B", RELAY, VECTOR_TIME + 11)).unwrap();
    let (ans_a, ans_b) = tokio::join!(
        post_promote(&harness, None, &req_a),
        post_promote(&harness, None, &req_b),
    );
    let statuses = [ans_a.status, ans_b.status];
    assert!(
        statuses == [200, 409] || statuses == [409, 200],
        "expected exactly one winner and one 409 primary-conflict, got {ans_a:?} / {ans_b:?}"
    );
    let loser = if ans_a.status == 409 { &ans_a } else { &ans_b };
    loser.refused(409, "primary-conflict");

    // The losing candidate or demoted machine 1 cannot initiate another promotion.
    let demoted_retry = sign_promote(1, 5, "Illegal Retry", RELAY, VECTOR_TIME + 20);
    post_promote(
        &harness,
        None,
        &serde_json::to_value(&demoted_retry).unwrap(),
    )
    .await
    .refused(409, "primary-conflict");

    // Directory holds strictly one primary.
    let listed: MachineList = serde_json::from_value(harness.list(&token).await.body).unwrap();
    let primaries = listed
        .machines
        .iter()
        .filter(|m| m.role == MachineRole::Primary)
        .count();
    assert_eq!(primaries, 1, "expected single primary: {listed:?}");
}

#[tokio::test]
async fn promotion_rejects_replay_stale_forged_cross_account_and_unknown_handover() {
    let harness = Harness::start().await;
    let token_a = harness.session(ACCOUNT, &json!({}));
    let token_b = harness.session("user_other_account", &json!({}));

    assert_eq!(
        harness
            .link(&token_a, &link(1, ACCOUNT, VECTOR_TIME))
            .await
            .status,
        200
    );
    assert_eq!(
        harness
            .link(&token_b, &link(9, "user_other_account", VECTOR_TIME))
            .await
            .status,
        200
    );

    // Wrong relay domain -> 400 bad-request.
    let wrong_relay = sign_promote(1, 2, "New Primary", "other.example", VECTOR_TIME + 1);
    post_promote(&harness, None, &serde_json::to_value(&wrong_relay).unwrap())
        .await
        .refused(400, "bad-request");

    // Same machine old == new -> 400 bad-request.
    let same_machine = sign_promote(1, 1, "Same Key", RELAY, VECTOR_TIME + 1);
    post_promote(
        &harness,
        None,
        &serde_json::to_value(&same_machine).unwrap(),
    )
    .await
    .refused(400, "bad-request");

    // Forged signature (signed by wrong key) -> 403 bad-signature.
    let mut forged = sign_promote(1, 2, "Forged", RELAY, VECTOR_TIME + 2);
    let statement = KeyHandoverStatement::new(
        Role::Machine,
        machine(1).public_key(),
        machine(2).public_key(),
        UnixMillis::new(VECTOR_TIME + 2).unwrap(),
    );
    forged.old_signature = SecretKey::from_bytes(&[77_u8; 32]).sign(&statement);
    post_promote(&harness, None, &serde_json::to_value(&forged).unwrap())
        .await
        .refused(403, "bad-signature");

    // Target linked to another account -> 409 linked-elsewhere.
    let cross_account = sign_promote(1, 9, "Hijack Attempt", RELAY, VECTOR_TIME + 3);
    post_promote(
        &harness,
        None,
        &serde_json::to_value(&cross_account).unwrap(),
    )
    .await
    .refused(409, "linked-elsewhere");

    // Wrong account bearer token -> 403 not-yours.
    let good = sign_promote(1, 2, "New Primary", RELAY, VECTOR_TIME + 4);
    post_promote(
        &harness,
        Some(&token_b),
        &serde_json::to_value(&good).unwrap(),
    )
    .await
    .refused(403, "not-yours");

    // Stale timestamp (> 5 minutes old) -> 400 stale.
    let now_ms = VECTOR_TIME + 600_000;
    harness.clock.set(now_ms);
    let stale = sign_promote(1, 2, "Stale Req", RELAY, VECTOR_TIME + 5);
    post_promote(&harness, None, &serde_json::to_value(&stale).unwrap())
        .await
        .refused(400, "stale");

    // Valid promote succeeds at current clock.
    let valid = sign_promote(1, 2, "Valid Promoted", RELAY, now_ms);
    let valid_body = serde_json::to_value(&valid).unwrap();
    assert_eq!(post_promote(&harness, None, &valid_body).await.status, 200);

    // Exact replay of accepted request -> 400 replayed.
    post_promote(&harness, None, &valid_body)
        .await
        .refused(400, "replayed");

    // Unknown machine handover -> 404 not-found.
    get_handover(&harness, &machine_id(99))
        .await
        .refused(404, "not-found");
}
