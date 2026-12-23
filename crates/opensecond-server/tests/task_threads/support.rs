//! Shared helpers for task-thread integration tests.
#![expect(
    clippy::unwrap_used,
    reason = "test helpers: a failure here fails the test that called them"
)]

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::future::BoxFuture;
use opensecond_core::{MessageId, RoomId};
use opensecond_db::Database;
use opensecond_server::app::{Dependencies, WorkerSetup};
use opensecond_server::services::ember_model::{Catalog, EmberModels, Provider};
use opensecond_server::services::talk::{Assistant, AssistantError, LiveSink, Turn};
use opensecond_server::services::tasks::NoWorkers;
use opensecond_server::services::workers::WorkerRuntime;

use crate::common::TestApp;
use crate::fake_cli::FakeCli;
use crate::worker_common::worker_config;

#[derive(Debug)]
struct EchoAssistant;

impl Assistant for EchoAssistant {
    fn respond(
        &self,
        turn: Turn,
        _live: LiveSink,
    ) -> BoxFuture<'_, Result<Option<String>, AssistantError>> {
        Box::pin(async move { Ok(Some(format!("Room echo: {}", turn.prompt))) })
    }
}

pub(crate) fn api_room_id(room: RoomId) -> opensecond_api::ids::RoomId {
    opensecond_api::ids::RoomId::from(room.get())
}

pub(crate) fn api_msg_id(message: MessageId) -> opensecond_api::ids::MessageId {
    opensecond_api::ids::MessageId::from(message.get())
}

pub(crate) async fn thread_app(cli: Option<Arc<FakeCli>>, with_catalog: bool) -> TestApp {
    let kept_models: Arc<Mutex<Option<EmberModels>>> = Arc::default();
    let models_slot = Arc::clone(&kept_models);
    TestApp::with_agent_and(
        move |db: &Database, clock, _| {
            if with_catalog {
                let catalog = Catalog::default()
                    .with(
                        Provider::Claude,
                        &[
                            "claude-sonnet-4=Claude Sonnet".to_owned(),
                            "claude-opus-4=Claude Opus".to_owned(),
                        ],
                        vec!["a1".to_owned()],
                    )
                    .with(
                        Provider::Gemini,
                        &["gemini-neon=Gemini Neon".to_owned()],
                        vec!["plan-a".to_owned()],
                    );
                *models_slot.lock().unwrap() = Some(EmberModels::new(
                    db.settings(),
                    db.rooms(),
                    db.messages(),
                    clock as _,
                    catalog,
                    None,
                ));
            }
            Arc::new(EchoAssistant)
        },
        move |deps, _| {
            let ember_models = kept_models.lock().unwrap().take();
            let worker_setup = match cli {
                Some(spawner) => WorkerSetup {
                    runtime: Some(WorkerRuntime {
                        spawner,
                        config: worker_config(),
                    }),
                    ..WorkerSetup::default()
                },
                None => WorkerSetup::default(),
            };
            Dependencies {
                workers: Arc::new(NoWorkers),
                task_plans: true,
                worker_setup,
                ember_models,
                ..deps
            }
        },
    )
    .await
}

pub(crate) async fn wait_until<F, Fut>(label: &str, mut cond: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if cond().await {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {label}");
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}

pub(crate) async fn setup_box(app: &TestApp, online: bool) {
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    if online {
        app.state.runners().heard("box");
    }
}

pub(crate) async fn create_room(app: &TestApp, name: &str) -> opensecond_core::room::Room {
    let db = Database::connect(&app.url).await.unwrap();
    db.rooms().create(name, app.clock_now()).await.unwrap()
}

pub(crate) async fn send_room_turn(
    app: &TestApp,
    session: &opensecond_core::session::Session,
    room: RoomId,
    text: &str,
) -> opensecond_api::chat::ChatMessage {
    let res = app
        .call(
            crate::common::Call::post(opensecond_api::paths::TALK)
                .token(session)
                .json(&serde_json::json!({ "text": text, "room": room.get() })),
        )
        .await;
    assert_eq!(res.status, 200, "{}", res.text);
    app.settle().await;
    let state: opensecond_api::state::State = app
        .call(
            crate::common::Call::get(opensecond_api::paths::STATE)
                .query(&format!("room={}", room.get()))
                .token(session),
        )
        .await
        .read_as();
    state.chat.into_iter().last().unwrap()
}

pub(crate) async fn seed_direct_session(
    app: &TestApp,
    machine: &str,
    id: &str,
    title: &str,
    cwd: &str,
) {
    let res = app
        .call(
            crate::common::Call::post("/api/runner/events")
                .header("authorization", &format!("Bearer tok-{machine}"))
                .json(&serde_json::json!({
                    "machine": machine,
                    "kind": "session",
                    "at": "2026-11-30T06:00:00Z",
                    "session": {
                        "id": id,
                        "title": title,
                        "project": "opensecond",
                        "status": "idle",
                        "cwd": cwd,
                        "meta": { "direct": true }
                    }
                })),
        )
        .await;
    assert_eq!(res.status, 200, "{}", res.text);
}
