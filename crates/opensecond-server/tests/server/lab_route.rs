//! The Lab's routes (developer mode): receipts read from what the gates kept, labels kept
//! and replaced, the scoreboard and its baseline, and a replay that changes nothing.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers seed the plugins' tables: a failure there fails the test"
)]

use opensecond_api::lab::{
    LabLabel, LabLabels, LabReplay, LabScoreboard, LabStage, LabTrace, LabVerdict,
};
use opensecond_api::paths;
use opensecond_core::Clock as _;
use opensecond_db::SqlValue;
use serde_json::{Value, json};

use crate::common::{Call, TestApp};

/// Keeps what the gates would have kept: three Perceive decisions, two Focus routings (one
/// with its gate inputs) and a task sync, and two Beliefs receipts.
async fn seed(app: &TestApp) {
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock.now().as_second();
    seed_perceive(&db, now).await;
    seed_focus(&db, now).await;
    seed_beliefs(&db, now).await;
    seed_compact(&db, now).await;
    db.log()
        .add(
            opensecond_server::services::talk::QUIET_TURN_LINE,
            app.clock.now(),
        )
        .await
        .unwrap();
}

async fn seed_perceive(db: &opensecond_db::Database, now: i64) {
    let perceive = db.plugin_store("perceive").unwrap();
    perceive
        .execute(
            "CREATE TABLE IF NOT EXISTS plugin_perceive_decisions (
                decision_id TEXT PRIMARY KEY,
                scope TEXT NOT NULL,
                room_id INTEGER NOT NULL,
                envelope_id TEXT NOT NULL,
                message_id INTEGER,
                social_tone TEXT NOT NULL,
                summary_notes TEXT NOT NULL,
                dialogue_act TEXT,
                modality TEXT,
                cascade_action TEXT NOT NULL,
                calibrated_confidence REAL NOT NULL,
                mutated_claims INTEGER NOT NULL,
                quarantined_claims INTEGER NOT NULL,
                requires_escalation INTEGER NOT NULL,
                saturated INTEGER NOT NULL,
                decision_json TEXT NOT NULL,
                created_at_secs INTEGER NOT NULL
            )",
            Vec::new(),
        )
        .await
        .unwrap();
    for (id, action, confidence, ago) in [
        ("d-accept", "accept_local", 0.93, 60),
        ("d-escalate", "escalate", 0.61, 120),
        ("d-abstain", "abstain", 0.2, 180),
    ] {
        perceive
            .execute(
                "INSERT INTO plugin_perceive_decisions (decision_id, scope, room_id, envelope_id, \
                 message_id, social_tone, summary_notes, dialogue_act, modality, cascade_action, \
                 calibrated_confidence, mutated_claims, quarantined_claims, requires_escalation, \
                 saturated, decision_json, created_at_secs) \
                 VALUES (?, 'room:1', 1, ?, ?, 'neutral', '', 'inform', 'fact', ?, ?, 0, 0, ?, 0, '{}', ?)",
                vec![
                    SqlValue::Text(id.to_owned()),
                    SqlValue::Text(format!("e-{id}")),
                    if id == "d-accept" {
                        SqlValue::Integer(42)
                    } else {
                        SqlValue::Null
                    },
                    SqlValue::Text(action.to_owned()),
                    SqlValue::Real(confidence),
                    SqlValue::Integer(i64::from(action == "escalate")),
                    SqlValue::Integer(now - ago),
                ],
            )
            .await
            .unwrap();
    }
    // An old decision, outside a one-day window.
    perceive
        .execute(
            "INSERT INTO plugin_perceive_decisions (decision_id, scope, room_id, envelope_id, \
             message_id, social_tone, summary_notes, dialogue_act, modality, cascade_action, \
             calibrated_confidence, mutated_claims, quarantined_claims, requires_escalation, \
             saturated, decision_json, created_at_secs) \
             VALUES ('d-old', 'room:1', 1, 'e-old', NULL, 'neutral', '', NULL, NULL, \
             'accept_local', 0.9, 0, 0, 0, 0, '{}', ?)",
            vec![SqlValue::Integer(now - 3 * 86_400)],
        )
        .await
        .unwrap();
}

async fn seed_focus(db: &opensecond_db::Database, now: i64) {
    let focus = db.plugin_store("focus").unwrap();
    focus
        .execute(
            "CREATE TABLE IF NOT EXISTS plugin_focus_events (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                scope_id TEXT NOT NULL,
                kind TEXT NOT NULL,
                summary TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at_secs INTEGER NOT NULL
            )",
            Vec::new(),
        )
        .await
        .unwrap();
    let gate = json!({
        "decision": "attach",
        "frameId": "f-b",
        "posterior": 0.61,
        "switchedFocus": true,
        "stackDepth": 2,
        "gate": {
            "frames": [
                {"frameId": "f-a", "posterior": 0.2, "affinity": 0.3},
                {"frameId": "f-b", "posterior": 0.61, "affinity": 0.45}
            ],
            "posteriorNew": 0.19,
            "topBefore": "f-a",
            "topMass": 1.0,
            "kappa": 2.5,
            "canSpawn": true
        }
    });
    for (kind, summary, payload, ago) in [
        ("stack_updated", "Routed turn msg-42 -> attach", gate, 30),
        (
            "candidate_created",
            "Routed turn msg-5 -> create_candidate",
            json!({"decision": "create_candidate", "posteriorNew": 0.7, "candidateId": "c-1"}),
            40,
        ),
        ("task_synced", "Synced task T-1", json!({"roomId": 1}), 50),
    ] {
        focus
            .execute(
                "INSERT INTO plugin_focus_events (scope_id, kind, summary, payload_json, created_at_secs) \
                 VALUES ('room:1', ?, ?, ?, ?)",
                vec![
                    SqlValue::Text(kind.to_owned()),
                    SqlValue::Text(summary.to_owned()),
                    SqlValue::Text(payload.to_string()),
                    SqlValue::Integer(now - ago),
                ],
            )
            .await
            .unwrap();
    }
}

async fn seed_beliefs(db: &opensecond_db::Database, now: i64) {
    let beliefs = db.plugin_store("beliefs").unwrap();
    for (id, outcome, ago) in [("b-1", "withdrawn", 10), ("b-2", "may_be_stale", 20)] {
        beliefs
            .execute(
                "INSERT INTO plugin_beliefs_receipts (event_id, task_id, outcome, label, note, at_secs) \
                 VALUES (?, 7, ?, 'Merge the release?', 'T-7 closed', ?)",
                vec![
                    SqlValue::Text(id.to_owned()),
                    SqlValue::Text(outcome.to_owned()),
                    SqlValue::Integer(now - ago),
                ],
            )
            .await
            .unwrap();
    }
}

fn compact_seed_receipt(
    decision: &str,
    acted: bool,
    summary: &str,
    numbers: &Value,
    action: &str,
    shadow: bool,
) -> Value {
    json!({
        "decision": decision,
        "acted": acted,
        "summary": summary,
        "anomaly": decision == "fire",
        "numbers": numbers,
        "facts": [
            {"key": "action", "value": action},
            {"key": "shadow", "value": if shadow { "true" } else { "false" }},
            {"key": "acted", "value": if acted { "true" } else { "false" }},
        ]
    })
}

async fn seed_compact(db: &opensecond_db::Database, now: i64) {
    let compact = db.plugin_store("compact").unwrap();
    let rows = [
        (
            901_i64,
            "shadow",
            (100_i64, 900_i64, 9_000_i64, 0_i64),
            ("fire", "cold_reset_checkpoint", 0.45_f64, false),
            compact_seed_receipt(
                "fire",
                false,
                "Would start fresh from a checkpoint: 10k -> 3k tokens, saving $0.450 over 6 turns",
                &json!([
                    {"key": "tokens_before", "value": 10_000.0},
                    {"key": "tokens_after", "value": 3_000.0},
                    {"key": "net_saving_usd", "value": 0.45, "threshold": 0.0}
                ]),
                "cold_reset_checkpoint",
                true,
            ),
            35_i64,
        ),
        (
            902_i64,
            "shadow",
            (50_i64, 8_950_i64, 1_000_i64, 0_i64),
            ("hold", "resume_warm", -0.05_f64, false),
            compact_seed_receipt(
                "hold",
                false,
                "Resume: 10k tokens, cache warm",
                &json!([
                    {"key": "tokens_before", "value": 10_000.0},
                    {"key": "net_saving_usd", "value": -0.05, "threshold": 0.0}
                ]),
                "resume_warm",
                true,
            ),
            45_i64,
        ),
        (
            903_i64,
            "active",
            (40_i64, 4_560_i64, 400_i64, 1_i64),
            ("fire", "cold_reset_checkpoint", 0.25_f64, true),
            compact_seed_receipt(
                "fire",
                true,
                "Started fresh from a checkpoint: 15k -> 5k tokens, predicted saving $0.250 over 5 turns",
                &json!([
                    {"key": "tokens_before", "value": 15_000.0},
                    {"key": "tokens_after", "value": 5_000.0},
                    {"key": "net_saving_usd", "value": 0.25, "threshold": 0.0}
                ]),
                "cold_reset_checkpoint",
                false,
            ),
            55_i64,
        ),
    ];
    for (
        msg_id,
        mode,
        (input, read, write, fresh),
        (decision, action, saving, acted),
        receipt,
        ago,
    ) in rows
    {
        compact
            .execute(
                "INSERT INTO plugin_compact_turns (room_id, session_id, turn_index, message_id, \
                 at_secs, mode, model, input_tokens, cache_read_tokens, cache_write_tokens, \
                 cache_write_1h_tokens, output_tokens, api_calls, context_tokens, tool_outputs_json, \
                 compacted, fresh_session, decision, action, net_saving_usd, tokens_saved_per_turn, \
                 receipt_json) \
                 VALUES (1, 's-1', 1, ?, ?, ?, 'claude-opus-5-5', ?, ?, ?, 0, 200, 1, 10000, '[]', 0, ?, ?, ?, ?, ?, ?)",
                vec![
                    SqlValue::Integer(msg_id),
                    SqlValue::Integer(now - ago),
                    SqlValue::Text(mode.to_owned()),
                    SqlValue::Integer(input),
                    SqlValue::Integer(read),
                    SqlValue::Integer(write),
                    SqlValue::Integer(fresh),
                    SqlValue::Text(decision.to_owned()),
                    SqlValue::Text(action.to_owned()),
                    SqlValue::Real(saving),
                    SqlValue::Integer(if acted { 10_000 } else { 7_000 }),
                    SqlValue::Text(receipt.to_string()),
                ],
            )
            .await
            .unwrap();
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "one walk through every Lab route over the same seeded receipts"
)]
pub(crate) async fn the_lab_reads_receipts_labels_scores_and_replays() {
    let app = TestApp::new().await;
    seed(&app).await;
    let session = app.sign_in().await;

    let trace = app.call(Call::get(paths::LAB_TRACE).token(&session)).await;
    assert_eq!(trace.status, 200);
    let trace: LabTrace = trace.read_as();
    assert_eq!(trace.days, 7);
    assert_eq!(trace.total, 12);
    assert_eq!(trace.receipts[0].id, "beliefs:b-1");
    let compact_source = trace
        .sources
        .iter()
        .find(|s| s.stage == LabStage::Compact)
        .unwrap();
    assert!(compact_source.live);
    assert_eq!(compact_source.receipts, 3);
    let compact_trace: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("stage=compact")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(compact_trace.total, 3);
    assert_eq!(compact_trace.receipts[0].id, "compact:1:901");
    let perceive = trace
        .sources
        .iter()
        .find(|s| s.stage == LabStage::Perceive)
        .unwrap();
    assert_eq!(perceive.receipts, 4);
    assert!((trace.thresholds.tau_high - 0.85).abs() < 1e-9);
    let escalation = trace
        .receipts
        .iter()
        .find(|r| r.id == "perceive:d-escalate")
        .unwrap();
    assert!(escalation.anomaly);
    assert_eq!(escalation.numbers[0].key, "calibrated_confidence");
    assert_eq!(
        escalation.numbers[0].threshold,
        Some(trace.thresholds.tau_high)
    );

    let decisions: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("decisions=true")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(decisions.total, 11);
    assert!(decisions.receipts.iter().all(|r| r.gate_decision));
    let day: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("days=1&stage=perceive")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(day.total, 3);
    let about: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("message=42")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        about
            .receipts
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["focus:1", "perceive:d-accept"]
    );
    let anomalies: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("anomalies=true&q=Merge")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        anomalies
            .receipts
            .iter()
            .map(|r| r.id.as_str())
            .collect::<Vec<_>>(),
        ["beliefs:b-2"]
    );

    // A label is kept, and labeling again replaces it.
    for verdict in ["right", "wrong_stay_quiet"] {
        let kept = app
            .call(Call::post(paths::LAB_LABELS).token(&session).json(
                &json!({"receiptId": "perceive:d-accept", "verdict": verdict, "note": " checked "}),
            ))
            .await;
        assert_eq!(kept.status, 200);
        let kept: LabLabel = kept.read_as();
        assert_eq!(kept.verdict.as_str(), verdict);
        assert_eq!(kept.note.as_deref(), Some("checked"));
    }
    let labels = app.call(Call::get(paths::LAB_LABELS).token(&session)).await;
    assert_eq!(labels.status, 200);
    let labels: LabLabels = labels.read_as();
    assert_eq!(labels.labels.len(), 1);
    assert_eq!(labels.labels[0].verdict, LabVerdict::WrongStayQuiet);
    let unlabeled: LabTrace = app
        .call(
            Call::get(paths::LAB_TRACE)
                .query("unlabeled=true")
                .token(&session),
        )
        .await
        .read_as();
    assert_eq!(unlabeled.total, 11);

    let board = app
        .call(Call::get(paths::LAB_SCOREBOARD).token(&session))
        .await;
    assert_eq!(board.status, 200);
    let board: LabScoreboard = board.read_as();
    assert_eq!(board.receipts, 12);
    assert_eq!(
        (
            board.perceive.accept,
            board.perceive.escalate,
            board.perceive.abstain
        ),
        (2, 1, 1)
    );
    assert_eq!(
        (board.focus.routed, board.focus.attach, board.focus.switches),
        (2, 1, 1)
    );
    assert_eq!(board.focus.candidates, 1);
    assert_eq!(
        (board.beliefs.withdrawn, board.beliefs.may_be_stale),
        (1, 1)
    );
    assert_eq!(board.wake.quiet_turns, 1);
    assert_eq!(
        (
            board.compact.turns,
            board.compact.scored,
            board.compact.fired,
            board.compact.acted
        ),
        (3, 3, 2, 1)
    );
    assert!((board.compact.predicted_saving_usd - 0.70).abs() < 1e-9);
    assert!((board.compact.shadow_tokens_per_turn.unwrap() - 10_000.0).abs() < 1e-9);
    assert!((board.compact.shadow_cache_hit_rate.unwrap() - 0.4925).abs() < 1e-9);
    assert!((board.compact.active_tokens_per_turn.unwrap() - 5_000.0).abs() < 1e-9);
    assert!((board.compact.active_cache_hit_rate.unwrap() - 0.912).abs() < 1e-9);
    assert_eq!(board.labels.labeled, 1);
    assert_eq!(board.labels.precision, Some(0.0));
    // Gate decisions: 4 Perceive, 2 Focus routings, 2 Beliefs, 3 Compact; acted on 2 + 2 + 1 + 1.
    assert_eq!((board.baseline.candidates, board.baseline.budget), (11, 6));
    let again: LabScoreboard = app
        .call(Call::get(paths::LAB_SCOREBOARD).token(&session))
        .await
        .read_as();
    assert_eq!(again.baseline, board.baseline);

    // The same thresholds change nothing; a lower accept cutoff accepts the escalation, and
    // a stricter attach cutoff turns the switch into an abstain.
    let same: LabReplay = app
        .call(
            Call::post(paths::LAB_REPLAY)
                .token(&session)
                .json(&json!({})),
        )
        .await
        .read_as();
    assert_eq!(same.changed, 0);
    assert_eq!(same.replayed, 6);
    let body = json!({"tauHigh": 0.55, "attachThreshold": 0.7});
    let replay = app
        .call(Call::post(paths::LAB_REPLAY).token(&session).json(&body))
        .await;
    assert_eq!(replay.status, 200);
    let replay: LabReplay = replay.read_as();
    assert_eq!((replay.before.accept, replay.after.accept), (2, 3));
    assert_eq!((replay.before.switches, replay.after.switches), (1, 0));
    assert_eq!(replay.changed, 2);
    assert_eq!(replay.exact, 1);
    assert!((replay.candidate.tau_high - 0.55).abs() < 1e-9);
    assert_eq!(replay.labeled, 1);
    let twice: LabReplay = app
        .call(Call::post(paths::LAB_REPLAY).token(&session).json(&body))
        .await
        .read_as();
    assert_eq!((twice.after, twice.flips), (replay.after, replay.flips));
    // Nothing live changed: the trace reads as before.
    let after: LabTrace = app
        .call(Call::get(paths::LAB_TRACE).token(&session))
        .await
        .read_as();
    assert_eq!(after.total, 12);
}

#[tokio::test]
pub(crate) async fn the_lab_refuses_bad_requests_and_needs_a_session() {
    let app = TestApp::new().await;
    for call in [
        Call::get(paths::LAB_TRACE),
        Call::get(paths::LAB_LABELS),
        Call::post(paths::LAB_LABELS).json(&json!({"receiptId": "perceive:x", "verdict": "right"})),
        Call::get(paths::LAB_SCOREBOARD),
        Call::post(paths::LAB_REPLAY).json(&json!({})),
    ] {
        assert_eq!(app.call(call).await.status, 401);
    }

    let session = app.sign_in().await;
    let long_note = "x".repeat(281);
    let bad_labels: [Value; 4] = [
        json!({"receiptId": "nothing:1", "verdict": "right"}),
        json!({"receiptId": "perceive:", "verdict": "right"}),
        json!({"receiptId": "perceive:x", "verdict": "sometimes"}),
        json!({"receiptId": "perceive:x", "verdict": "right", "note": long_note}),
    ];
    for body in &bad_labels {
        let refused = app
            .call(Call::post(paths::LAB_LABELS).token(&session).json(body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
    }
    let bad_replays: [Value; 3] = [
        json!({"tauLow": 0.9, "tauHigh": 0.5}),
        json!({"minMargin": 2}),
        json!({"kappa": 1}),
    ];
    for body in &bad_replays {
        let refused = app
            .call(Call::post(paths::LAB_REPLAY).token(&session).json(body))
            .await;
        assert_eq!(refused.status, 400, "{body}");
    }
}
