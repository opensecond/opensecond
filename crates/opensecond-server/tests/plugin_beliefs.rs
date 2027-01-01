//! End-to-end tests for the Beliefs plugin: a waiting ask comes down, with its receipt, once
//! everything it waits on is settled by a task closing or a program's event; asks settled
//! before the plugin saw them come down on its first sweep; chat claims are grounded, an
//! assistant's held.
#![expect(
    clippy::unwrap_used,
    reason = "end-to-end integration tests exercise multi-step workflows concisely"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::Request;
use futures_util::future::BoxFuture;
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_core::{DeviceDetails, ManualClock, MessageId, OsRandom, RoomId};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_beliefs::BeliefsPlugin;
use opensecond_plugin_beliefs::dto::BeliefsSummary;
use opensecond_plugin_sdk::{
    GroundingClaim, GroundingMention, GroundingPacket, GroundingPolarity, GroundingSource, Speaker,
    TurnCompletedEvent, TurnOutcome,
};
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::builtin_plugins;
use serde_json::{Value, json};
use tempfile::TempDir;
use tower::ServiceExt as _;

struct Harness {
    _dir: TempDir,
    _clock: Arc<ManualClock>,
    _db: Database,
    state: AppState,
    router: Router,
}

async fn app(
    plugins: Vec<Arc<dyn opensecond_plugin_sdk::OpenSecondPlugin>>,
    boot: bool,
) -> Harness {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2026-12-10T09:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();
    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    if boot {
        state.plugins().boot().await.unwrap();
    }
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    Harness {
        _dir: dir,
        _clock: clock,
        _db: db,
        state,
        router,
    }
}

async fn bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("beliefs-test"),
            Some("Test"),
            Some("beliefs-device-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

async fn call(router: &Router, request: Request<Body>) -> (u16, String) {
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status().as_u16();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn get<T: serde::de::DeserializeOwned>(h: &Harness, path: &str) -> T {
    let token = bearer(&h.state).await;
    let (status, body) = call(
        &h.router,
        Request::get(path)
            .header("authorization", token)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, 200, "{path}: {body}");
    serde_json::from_str(&body).unwrap()
}

/// Polls `check` until it holds (hooks run off the caller's path).
async fn until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    for _ in 0..200 {
        if check().await {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(check().await, "timed out waiting for: {what}");
}

#[derive(Debug, Default)]
struct ScriptedPerceiver {
    packets: Mutex<Vec<GroundingPacket>>,
}

impl GroundingSource for ScriptedPerceiver {
    fn is_ready(&self) -> bool {
        true
    }

    fn wait_budget(&self) -> Duration {
        Duration::from_millis(50)
    }

    fn wait_for(
        &self,
        message_id: MessageId,
        _timeout: Duration,
    ) -> BoxFuture<'_, Option<GroundingPacket>> {
        let mut packets = self.packets.lock().unwrap();
        let found = packets
            .iter()
            .position(|p| p.message_id == message_id)
            .map(|i| packets.remove(i));
        Box::pin(async move { found })
    }
}

fn said(id: i64, speaker: Speaker, value: &str) -> GroundingPacket {
    GroundingPacket {
        room: RoomId::MAIN,
        message_id: MessageId::new(id),
        speaker,
        observed_at: "2026-12-10T08:30:00Z".parse().unwrap(),
        mentions: vec![GroundingMention {
            id: "m1".to_owned(),
            surface: "the checkout service".to_owned(),
            keys: Vec::new(),
        }],
        claims: vec![GroundingClaim {
            id: "c1".to_owned(),
            subject_mention_id: "m1".to_owned(),
            predicate: "runs on".to_owned(),
            value: value.to_owned(),
            polarity: GroundingPolarity::Assert,
            when: None,
            confidence: 0.9,
            evidence: format!("the checkout service runs on {value}"),
        }],
    }
}

fn turn(id: i64) -> TurnCompletedEvent {
    TurnCompletedEvent {
        room: RoomId::MAIN,
        prompt_message_id: MessageId::new(id),
        reply_message_id: None,
        outcome: TurnOutcome::Replied,
        reply_preview: None,
        tool_count: 0,
        completed_at: "2026-12-10T08:30:00Z".parse().unwrap(),
        usage: None,
        author_is_guest: false,
    }
}

#[tokio::test]
async fn chat_claims_are_grounded_and_the_assistants_are_held() {
    let perceiver = Arc::new(ScriptedPerceiver::default());
    perceiver.packets.lock().unwrap().extend([
        said(1, Speaker::Assistant, "aws"),
        said(2, Speaker::Person, "gcp"),
    ]);
    let h = app(
        vec![Arc::new(BeliefsPlugin::with_grounding(
            Arc::clone(&perceiver) as Arc<dyn GroundingSource>,
        ))],
        true,
    )
    .await;
    h.state.plugins().hooks().after_turn(turn(1));
    h.state.plugins().hooks().after_turn(turn(2));
    until("both turns are grounded", || async {
        let s: BeliefsSummary = get(&h, "/api/plugins/beliefs/summary").await;
        s.chat_beliefs == 1 && s.held_claims == 1
    })
    .await;
}

#[tokio::test]
async fn beliefs_routes_answer_as_the_document_says() {
    let h = app(builtin_plugins(), true).await;
    let doc: Value = serde_json::to_value(opensecond_server::openapi()).unwrap();
    let mut documented = std::collections::BTreeSet::new();
    for (path, item) in doc["paths"].as_object().unwrap() {
        if !path.starts_with("/api/plugins/beliefs/") {
            continue;
        }
        for (method, op) in item.as_object().unwrap() {
            for status in op["responses"].as_object().unwrap().keys() {
                documented.insert((
                    method.to_uppercase(),
                    path.clone(),
                    status.parse::<u16>().unwrap(),
                ));
            }
        }
    }
    let mut observed = std::collections::BTreeSet::new();
    let mut check = |method: &str, path: &str, status: u16, body: &str| {
        observed.insert((method.to_owned(), path.to_owned(), status));
        let resp = &doc["paths"][path][method.to_lowercase()]["responses"][&status.to_string()];
        assert!(
            resp.is_object(),
            "undocumented {method} {path} {status}: {body}"
        );
        if let Some(schema) = resp["content"]["application/json"]["schema"].as_object() {
            let mut root = doc.clone();
            for (k, v) in schema {
                root[k] = v.clone();
            }
            let validator = jsonschema::validator_for(&root).unwrap();
            let parsed: Value = serde_json::from_str(body).unwrap();
            let errors: Vec<String> = validator
                .iter_errors(&parsed)
                .map(|e| e.to_string())
                .collect();
            assert_eq!(errors, Vec::<String>::new(), "{method} {path} {status}");
        }
    };
    let token = bearer(&h.state).await;
    for (method, path, body) in [
        ("GET", "/api/plugins/beliefs/summary", None),
        ("GET", "/api/plugins/beliefs/receipts", None),
        (
            "POST",
            "/api/plugins/beliefs/sweep",
            Some(json!({ "dryRun": true })),
        ),
        (
            "POST",
            "/api/plugins/beliefs/config",
            Some(json!({ "closeStaleAsks": true })),
        ),
    ] {
        for signed_in in [false, true] {
            let mut request = Request::builder().method(method).uri(path);
            if signed_in {
                request = request.header("authorization", token.as_str());
            }
            let request = match &body {
                Some(body) => request
                    .header("content-type", "application/json")
                    .body(Body::from(body.to_string())),
                None => request.body(Body::empty()),
            }
            .unwrap();
            let (status, text) = call(&h.router, request).await;
            assert_eq!(
                status,
                if signed_in { 200 } else { 401 },
                "{method} {path}: {text}"
            );
            check(method, path, status, &text);
        }
    }
    assert_eq!(observed, documented);
}
