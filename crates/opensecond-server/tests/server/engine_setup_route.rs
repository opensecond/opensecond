//! `POST /api/runners/{machine}/setup-engine`, `GET .../setup-engine/{job_id}` and
//! `PUT /api/account/lite-token`: starting and following guided setup on a device, one setup at
//! a time, the refusals, and the apps' sign-in held in memory.

use opensecond_api::connections::ConnectionView;
use opensecond_api::engine_setup::{EngineSetupJob, EngineSetupState, SetupEngine};
use opensecond_api::paths;
use opensecond_api::spaces::SpaceView;
use opensecond_core::session::Session;
use serde_json::json;

use crate::common::{Call, TestApp};

/// An app with the device `workstation`, whose setup keeps installing.
async fn app_with_a_device() -> TestApp {
    let app = TestApp::new().await;
    app.runners
        .on(&[("workstation", "Workstation", "workstation-token")]);
    app.runners.answer(
        "workstation",
        "/engines/doctor",
        json!({
            "os": "linux", "arch": "x86_64",
            "tools": { "curl": true, "bash": true },
            "engines": { "acp": { "enabled": false, "found": { "installed": false } } },
        }),
    );
    app.runners
        .answer("workstation", "/engines/setup", json!({ "id": "s-1" }));
    app.runners.answer(
        "workstation",
        "/engines/setup/",
        json!({ "phase": "installing" }),
    );
    app
}

#[tokio::test]
pub(crate) async fn setup_starts_one_job_per_device_and_is_followed() {
    let app = app_with_a_device().await;
    let session = app.sign_in().await;
    let path = paths::runner_setup_engine("workstation");
    let started = app
        .call(
            Call::post(&path)
                .token(&session)
                .json(&json!({ "engine": "acp" })),
        )
        .await;
    assert_eq!(started.status, 200);
    let job: EngineSetupJob = started.read_as();
    assert_eq!(job.engine, SetupEngine::Acp);
    assert_eq!(job.device_label, "Workstation");
    assert_eq!(job.state, EngineSetupState::Running);
    assert_eq!(job.steps[1].title, "Installing Gemini CLI");

    let again = app
        .call(
            Call::post(&path)
                .token(&session)
                .json(&json!({ "engine": "acp" })),
        )
        .await;
    assert_eq!(again.status, 409);

    let read = app
        .call(
            Call::get(&paths::runner_setup_engine_job("workstation", &job.job_id)).token(&session),
        )
        .await;
    assert_eq!(read.status, 200);
    assert_eq!(read.read_as::<EngineSetupJob>().job_id, job.job_id);

    let missing = app
        .call(Call::get(&paths::runner_setup_engine_job("workstation", "es-none")).token(&session))
        .await;
    assert_eq!(missing.status, 404);
}

#[tokio::test]
pub(crate) async fn setup_needs_a_session_a_device_and_an_engine() {
    let app = app_with_a_device().await;
    let path = paths::runner_setup_engine("workstation");
    let anonymous = app
        .call(Call::post(&path).json(&json!({ "engine": "acp" })))
        .await;
    assert_eq!(anonymous.status, 401);
    let anonymous_read = app
        .call(Call::get(&paths::runner_setup_engine_job(
            "workstation",
            "es-1",
        )))
        .await;
    assert_eq!(anonymous_read.status, 401);

    let session = app.sign_in().await;
    let unknown = app
        .call(
            Call::post(&paths::runner_setup_engine("nowhere"))
                .token(&session)
                .json(&json!({ "engine": "acp" })),
        )
        .await;
    assert_eq!(unknown.status, 404);
    let bad = app
        .call(
            Call::post(&path)
                .token(&session)
                .json(&json!({ "engine": "anything" })),
        )
        .await;
    assert_eq!(bad.status, 400);
}

#[tokio::test]
pub(crate) async fn the_lite_sign_in_is_held_in_memory_and_forgotten() {
    let app = TestApp::new().await;
    let anonymous = app
        .call(Call::put(paths::LITE_TOKEN).json(&json!({ "token": "tok-1" })))
        .await;
    assert_eq!(anonymous.status, 401);

    let session = app.sign_in().await;
    let held = app
        .call(
            Call::put(paths::LITE_TOKEN)
                .token(&session)
                .json(&json!({ "token": "tok-1" })),
        )
        .await;
    assert_eq!(held.status, 200);
    assert_eq!(held.json(), json!({ "signedIn": true }));
    assert!(app.state.ember_lite().signed_in());

    let bad = app
        .call(
            Call::put(paths::LITE_TOKEN)
                .token(&session)
                .json(&json!({ "token": 5 })),
        )
        .await;
    assert_eq!(bad.status, 400);

    let gone = app
        .call(
            Call::put(paths::LITE_TOKEN)
                .token(&session)
                .json(&json!({ "token": null })),
        )
        .await;
    assert_eq!(gone.json(), json!({ "signedIn": false }));
    assert!(!app.state.ember_lite().signed_in());
}

/// `workstation` has npm, so the Codex CLI can be installed there.
fn with_npm(app: &TestApp) {
    app.runners.answer(
        "workstation",
        "/engines/doctor",
        json!({
            "os": "linux", "arch": "x86_64",
            "tools": { "curl": true, "bash": true, "npm": true },
            "engines": { "codex": { "installed": false } },
        }),
    );
}

/// A Codex account on `workstation`, as its runner lists it.
fn codex_instance() -> serde_json::Value {
    json!({
        "instances": [{
            "id": "codex-main",
            "driver": "codex",
            "device": "workstation",
            "label": "Codex",
            "initials": "CX",
            "enabled": true,
            "health": { "installed": true, "auth": "authenticated" },
            "source": "runner",
        }],
    })
}

/// Reads the job `id` until `done` says it's where the test wants it.
#[expect(
    clippy::expect_used,
    reason = "test helper: a job that never gets there fails the test"
)]
async fn job_until(
    app: &TestApp,
    session: &Session,
    id: &str,
    done: impl Fn(&EngineSetupJob) -> bool,
) -> EngineSetupJob {
    tokio::time::timeout(std::time::Duration::from_secs(20), async {
        loop {
            let now: EngineSetupJob = app
                .call(Call::get(&paths::runner_setup_engine_job("workstation", id)).token(session))
                .await
                .read_as();
            if done(&now) {
                return now;
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    })
    .await
    .expect("the job never got there")
}

#[tokio::test]
pub(crate) async fn an_unknown_space_is_refused_before_anything_starts() {
    let app = app_with_a_device().await;
    let session = app.sign_in().await;
    let path = paths::runner_setup_engine("workstation");
    for body in [
        json!({ "engine": "codex", "spaceId": 999 }),
        json!({ "engine": "antigravity", "spaces": [1, 998] }),
    ] {
        let refused = app
            .call(Call::post(&path).token(&session).json(&body))
            .await;
        assert_eq!(refused.status, 422, "{body}");
        let error = refused.json()["error"].as_str().unwrap().to_owned();
        assert!(error.starts_with("unknown_space"), "{error}");
    }
    assert!(
        !app.runners
            .requests()
            .iter()
            .any(|r| r.path.starts_with("/engines")),
        "a refused setup reached the device"
    );
    let personal = app
        .call(
            Call::post(&path)
                .token(&session)
                .json(&json!({ "engine": "codex", "spaceId": 1 })),
        )
        .await;
    assert_eq!(personal.status, 200);
}

#[tokio::test]
pub(crate) async fn codex_hands_back_its_sign_in_page_and_code() {
    let app = app_with_a_device().await;
    with_npm(&app);
    app.runners.answer(
        "workstation",
        "/engines/setup/",
        json!({
            "phase": "signing_in",
            "signInUrl": "https://auth.example.com/codex/device",
            "signInCode": "WXYZ-9876",
        }),
    );
    let session = app.sign_in().await;
    let started = app
        .call(
            Call::post(&paths::runner_setup_engine("workstation"))
                .token(&session)
                .json(&json!({ "engine": "codex" })),
        )
        .await;
    assert_eq!(started.status, 200);
    let job: EngineSetupJob = started.read_as();
    assert_eq!(job.engine, SetupEngine::Codex);
    assert_eq!(job.steps[1].title, "Installing Codex CLI");
    let signing = job_until(&app, &session, &job.job_id, |j| {
        j.state == EngineSetupState::SignIn
    })
    .await;
    assert_eq!(
        signing.sign_in_url.as_deref(),
        Some("https://auth.example.com/codex/device")
    );
    assert_eq!(signing.sign_in_code.as_deref(), Some("WXYZ-9876"));
    let on_device = app
        .runners
        .requests()
        .into_iter()
        .find(|r| r.verb == "POST" && r.path == "/engines/setup")
        .expect("the setup started on the device");
    assert_eq!(on_device.body.unwrap()["engine"], "codex");
}

#[tokio::test]
pub(crate) async fn a_ready_engine_binds_its_accounts_to_the_space_picked_first() {
    let app = app_with_a_device().await;
    with_npm(&app);
    app.runners.answer(
        "workstation",
        "/engines/setup/",
        json!({ "phase": "done", "version": "codex-cli 0.99.0" }),
    );
    app.runners
        .answer("workstation", "/providers", codex_instance());
    let session = app.sign_in().await;
    let office: SpaceView = app
        .call(
            Call::post(paths::SPACES)
                .token(&session)
                .json(&json!({ "name": "Office" })),
        )
        .await
        .read_as();
    let started = app
        .call(
            Call::post(&paths::runner_setup_engine("workstation"))
                .token(&session)
                .json(&json!({ "engine": "codex", "spaceId": office.id })),
        )
        .await;
    assert_eq!(started.status, 200);
    let job: EngineSetupJob = started.read_as();
    assert_eq!(job.spaces, vec![office.id]);
    let done = job_until(&app, &session, &job.job_id, |j| {
        matches!(j.state, EngineSetupState::Ready | EngineSetupState::Failed)
    })
    .await;
    assert_eq!(done.state, EngineSetupState::Ready, "{done:?}");
    let codex: ConnectionView = app
        .call(Call::get(&paths::connection("provider:workstation:codex-main")).token(&session))
        .await
        .read_as();
    assert_eq!(codex.spaces, vec![office.id]);
}
