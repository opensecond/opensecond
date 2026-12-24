//! The tools across rooms and to the owner: `room_send`, `rooms`, `room_create`, `room_update`,
//! `room_archive`, `tell_owner`, `send_file` and `set_routines`.

use std::time::Duration;

use axum::body::Body;
use http_body_util::BodyExt as _;
use opensecond_api::mcp::{RpcResponse, ToolsList};
use opensecond_api::paths;
use opensecond_api::room_target::{RoomTarget, RoomTargetPage};
use opensecond_api::rooms::{ROOMS_EVENT, RoomsChangeKind, RoomsEvent, Switcher};
use opensecond_api::state::State;
use opensecond_api::tasks::ProjectStatus;
use opensecond_core::RoomId;
use opensecond_core::agents::{Agent, AgentId};
use opensecond_core::push::Alert;
use opensecond_core::session::Session;
use opensecond_core::task::board::ProjectChange;
use opensecond_db::NewTask;
use opensecond_server::config::AuthMode;
use opensecond_server::mcp::flat::FLAT_HEADER;
use serde_json::{Value, json};

use crate::common::{Call, TestApp, text};
use crate::fake_push::FakePush;

#[tokio::test]
async fn room_send_hands_work_to_another_room_and_rooms_says_what_was_said() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let atlas = db.rooms().create("Atlas", app.clock_now()).await.unwrap();
    app.assistant.answers(&[], Some("Hello from the assistant"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Morning".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;

    let sent = app
        .call_tool(
            "room_send",
            json!({ "room": "atlas", "text": "Ship the fix today" }),
        )
        .await;
    assert_ne!(sent.is_error, Some(true));
    assert_eq!(text(&sent), "Sent to the Atlas room; it wakes with it.");
    let waiting = db.events().waiting(atlas.id, 100).await.unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].kind, "room");
    assert_eq!(waiting[0].text, "From the Main room: Ship the fix today");

    for (room, why) in [
        ("Main", "Not sent: that's this room"),
        ("Nowhere", "Not sent: no room \"Nowhere\""),
    ] {
        let refused = app
            .call_tool("room_send", json!({ "room": room, "text": "something" }))
            .await;
        assert_eq!(refused.is_error, Some(true), "{room}");
        assert_eq!(text(&refused), why);
    }
    let short = app
        .call_tool("room_send", json!({ "room": "atlas", "text": "hi" }))
        .await;
    assert_eq!(short.is_error, Some(true), "too short a text is refused");

    let rooms = app.call_tool("rooms", json!({})).await;
    let said = text(&rooms);
    assert!(said.starts_with("## Main\n["), "{said}");
    assert!(said.contains("] Owner: Morning"), "{said}");
    assert!(said.contains("] Main: Hello from the assistant"), "{said}");
    assert!(said.contains("\n\nNow:\n"), "{said}");
    assert!(said.contains("\"name\": \"Atlas\""), "{said}");
    let only = app.call_tool("rooms", json!({ "room": "atlas" })).await;
    assert!(text(&only).starts_with("Nothing said in any room since then."));
    let none = app.call_tool("rooms", json!({ "room": "nowhere" })).await;
    assert_eq!(text(&none), "No room \"nowhere\".");
    let later = app
        .call_tool("rooms", json!({ "since": "2999-01-01T00:00:00Z" }))
        .await;
    assert!(text(&later).starts_with("Nothing said in any room since then."));
    let did: Vec<String> = app
        .state
        .state()
        .state(RoomId::MAIN)
        .await
        .unwrap()
        .did
        .into_iter()
        .map(|line| line.text)
        .collect();
    assert!(did.contains(&"Handed to the Atlas room: Ship the fix today".to_owned()));
}

#[tokio::test]
async fn tell_opensecond_alerts_the_phones() {
    let app = TestApp::new().await;
    let none = app
        .call_tool("tell_owner", json!({ "title": "The site is down" }))
        .await;
    assert_eq!(
        text(&none),
        "Push is not set up on the server; say it in the chat."
    );

    let (apns, _fcm, senders) = FakePush::pair();
    let app = TestApp::with_push(AuthMode::Enforce, senders).await;
    let phone = app.sign_in().await;
    app.state
        .push()
        .register(
            &serde_json::from_value(json!({ "token": "ab".repeat(32) })).unwrap(),
            phone.device,
        )
        .await
        .unwrap();
    let sent = app
        .call_tool(
            "tell_owner",
            json!({ "title": "The site is down", "detail": "502 since 10:04" }),
        )
        .await;
    assert_eq!(text(&sent), "Sent.");
    let alerts: Vec<Alert> = apns.sent().into_iter().map(|(_, alert)| alert).collect();
    assert_eq!(alerts.len(), 1);
    assert_eq!(alerts[0].title(), "The site is down");
    assert_eq!(alerts[0].body(), "502 since 10:04");
}

#[tokio::test]
async fn send_file_goes_out_with_the_reply() {
    let app = TestApp::new().await;
    let dir = shown_dir();
    let picture = dir.path().join("chart.png");
    std::fs::write(&picture, b"not really a png").unwrap();

    let relative = app
        .call_tool("send_file", json!({ "path": "chart.png" }))
        .await;
    assert_eq!(relative.is_error, Some(true));
    let missing = app
        .call_tool("send_file", json!({ "path": "/nowhere/chart.png" }))
        .await;
    assert_eq!(missing.is_error, Some(true));
    assert!(
        text(&missing).starts_with("Not sent: "),
        "{}",
        text(&missing)
    );

    let attached = app
        .call_tool(
            "send_file",
            json!({ "path": picture.display().to_string() }),
        )
        .await;
    assert_eq!(
        text(&attached),
        "Attached chart.png; it goes out with your reply."
    );
    app.assistant.answers(&[], Some("Here is the chart."));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Show me".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(reply.text, "Here is the chart.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "chart.png");

    // A file sent on a turn that says nothing else still reaches the chat.
    app.call_tool(
        "send_file",
        json!({ "path": picture.display().to_string() }),
    )
    .await;
    app.assistant.answers(&[], Some("NO_REPLY"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Again".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(reply.text, "");
    assert_eq!(reply.files.len(), 1);
}

#[tokio::test]
async fn reply_files_line_attaches_valid_files_and_skips_unsafe_paths() {
    let app = TestApp::new().await;
    let dir = shown_dir();
    let report = dir.path().join("report.md");
    std::fs::write(&report, b"# Summary").unwrap();

    // 1. Valid `Files:` line at end attaches the file, serves it, and strips the line.
    app.assistant.answers(
        &[],
        Some(&format!("Summary ready.\n\nFiles: {}", report.display())),
    );
    app.state
        .talk()
        .talk(RoomId::MAIN, "Send report".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(reply.text, "Summary ready.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "report.md");
    let session = app.sign_in().await;
    let served = app
        .call(Call::get(&reply.files[0].url).token(&session))
        .await;
    assert_eq!(served.status, 200);
    assert_eq!(served.text, "# Summary");

    // 2. Hidden, sensitive, secret-dir, and `..` paths are NOT attached and remain untouched.
    let hidden = dir.path().join(".env");
    std::fs::write(&hidden, b"TOKEN=x").unwrap();
    let cert = dir.path().join("cert.pem");
    std::fs::write(&cert, b"CERT").unwrap();
    let secrets = app.state.secret_links().secrets_dir().to_path_buf();
    std::fs::create_dir_all(&secrets).unwrap();
    let key = secrets.join("openai.key");
    std::fs::write(&key, b"sk-test").unwrap();
    let climbing = format!(
        "{}/../secrets/openai.key",
        app.state.uploads().dir().display()
    );
    for bad in [
        hidden.display().to_string(),
        cert.display().to_string(),
        key.display().to_string(),
        climbing,
    ] {
        let text = format!("Refused.\n\nFiles: {bad}");
        app.assistant.answers(&[], Some(&text));
        app.state
            .talk()
            .talk(RoomId::MAIN, "Try bad".to_owned(), None)
            .await
            .unwrap();
        app.settle().await;
        let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
        let reply = chat.last().unwrap();
        assert_eq!(reply.text, text, "{bad}");
        assert!(reply.files.is_empty(), "{bad}");
    }

    // 3. Partial failure attaches the valid file and preserves the rejected path.
    app.assistant.answers(
        &[],
        Some(&format!(
            "Partial.\n\nFiles: {}, {}",
            report.display(),
            hidden.display()
        )),
    );
    app.state
        .talk()
        .talk(RoomId::MAIN, "Partial".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(
        reply.text,
        format!("Partial.\n\nFiles: {}", hidden.display())
    );
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "report.md");
}

#[tokio::test]
async fn reply_files_line_dedupes_with_send_file_and_lists_remote_hut_docs() {
    let app = TestApp::new().await;
    let dir = shown_dir();
    let report = dir.path().join("report.md");
    std::fs::write(&report, b"# Summary").unwrap();

    // Calling `send_file` and also writing `Files:` for the same file deduplicates.
    let queued = app
        .call_tool("send_file", json!({ "path": report.display().to_string() }))
        .await;
    assert_ne!(queued.is_error, Some(true));
    app.assistant
        .answers(&[], Some(&format!("Done.\n\nFiles: {}", report.display())));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Dedupe".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(reply.text, "Done.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "report.md");

    // `tools/list` clarifies remote hut support and `~/` paths for `send_file`.
    let list: ToolsList = serde_json::from_value(
        app.rpc("tools/list", json!({}))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    let send_file_tool = list
        .tools
        .iter()
        .find(|tool| tool.name == "send_file")
        .expect("send_file is listed");
    assert!(send_file_tool.description.contains("remote hut"));
    assert!(send_file_tool.description.contains("~/"));
    let path_desc = send_file_tool.input_schema["properties"]["path"]["description"]
        .as_str()
        .unwrap();
    assert!(path_desc.contains("remote hut"));
    assert!(path_desc.contains("~/"));
}

#[tokio::test]
async fn reply_files_line_resolves_local_tilde_paths() {
    let home = shown_dir();
    let notes = home.path().join("notes.md");
    std::fs::write(&notes, b"hello tilde").unwrap();
    let home_path = home.path().to_path_buf();
    let app = TestApp::with_dependencies(AuthMode::Enforce, move |deps, _| {
        opensecond_server::app::Dependencies {
            home: Some(home_path),
            ..deps
        }
    })
    .await;

    app.assistant
        .answers(&[], Some("Notes attached.\n\nFiles: ~/notes.md"));
    app.state
        .talk()
        .talk(RoomId::MAIN, "Show notes".to_owned(), None)
        .await
        .unwrap();
    app.settle().await;
    let chat = app.state.state().state(RoomId::MAIN).await.unwrap().chat;
    let reply = chat.last().unwrap();
    assert_eq!(reply.text, "Notes attached.");
    assert_eq!(reply.files.len(), 1);
    assert_eq!(reply.files[0].name, "notes.md");
}

/// A folder for files to show, not hidden (a temporary folder's default name starts with a
/// dot, and `send_file` never sends a hidden file).
#[expect(
    clippy::unwrap_used,
    reason = "a test helper: a failure fails the test"
)]
fn shown_dir() -> tempfile::TempDir {
    tempfile::Builder::new()
        .prefix("send-file-")
        .tempdir()
        .unwrap()
}

#[tokio::test]
async fn send_file_refuses_a_secret_directly_and_through_a_link() {
    let app = TestApp::new().await;
    let secrets = app.state.secret_links().secrets_dir().to_path_buf();
    std::fs::create_dir_all(&secrets).unwrap();
    let key = secrets.join("openai.key");
    std::fs::write(&key, b"sk-not-a-real-key").unwrap();
    let dir = shown_dir();
    // (Links need Unix here: on Windows, making one takes a privilege.)
    #[cfg(unix)]
    let links = {
        let link = dir.path().join("chart.png");
        std::os::unix::fs::symlink(&key, &link).unwrap();
        let folder_link = dir.path().join("reports");
        std::os::unix::fs::symlink(&secrets, &folder_link).unwrap();
        vec![link, folder_link.join("openai.key")]
    };
    #[cfg(not(unix))]
    let links = Vec::new();

    for path in std::iter::once(key.clone()).chain(links) {
        let refused = app
            .call_tool("send_file", json!({ "path": path.display().to_string() }))
            .await;
        assert_eq!(refused.is_error, Some(true), "{}", path.display());
        assert_eq!(
            text(&refused),
            "Not sent: that file never leaves the server",
            "{}",
            path.display()
        );
    }
    let climbing = format!(
        "{}/../secrets/openai.key",
        app.state.uploads().dir().display()
    );
    let refused = app
        .call_tool("send_file", json!({ "path": climbing }))
        .await;
    assert_eq!(refused.is_error, Some(true), "{climbing}");

    let hidden = dir.path().join(".env");
    std::fs::write(&hidden, b"TOKEN=x").unwrap();
    let refused = app
        .call_tool("send_file", json!({ "path": hidden.display().to_string() }))
        .await;
    assert_eq!(
        text(&refused),
        "Not sent: that file is hidden, or in a hidden folder"
    );

    let picture = dir.path().join("photo.png");
    std::fs::write(&picture, b"a picture").unwrap();
    app.call_tool(
        "send_file",
        json!({ "path": picture.display().to_string() }),
    )
    .await;
    let kept = std::fs::read_dir(app.state.uploads().dir())
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path();
    let again = app
        .call_tool("send_file", json!({ "path": kept.display().to_string() }))
        .await;
    assert_eq!(
        text(&again),
        "Not sent: that file is one of the chat's files already"
    );
}

// Unix only: each file is reached through a link, which on Windows takes a privilege to make.
#[cfg(unix)]
#[tokio::test]
async fn send_file_refuses_what_a_runner_is_never_sent() {
    let app = TestApp::new().await;
    let token = app.dir().join(crate::common::PRIVATE_FILES[0]);
    std::fs::write(&token, b"runner-token").unwrap();
    let dir = shown_dir();
    for (name, target) in [
        ("db.png", app.dir().join("opensecond.db")),
        ("journal.png", app.dir().join("opensecond.db-wal")),
        ("token.png", token),
    ] {
        if !target.exists() {
            std::fs::write(&target, b"x").unwrap();
        }
        let link = dir.path().join(name);
        std::os::unix::fs::symlink(&target, &link).unwrap();
        let refused = app
            .call_tool("send_file", json!({ "path": link.display().to_string() }))
            .await;
        assert_eq!(
            text(&refused),
            "Not sent: that file never leaves the server",
            "{}",
            target.display()
        );
    }
}

#[tokio::test]
async fn set_routines_replaces_the_routines_and_the_quiet_hours() {
    let app = TestApp::new().await;
    let routines = app.state.routines().unwrap();
    let defaults = routines.routines().await.unwrap();
    assert!(defaults[0].what.starts_with("Morning brief"));
    let saved = app
        .call_tool(
            "set_routines",
            json!({ "routines": [{ "at": "07:15", "what": "Morning brief: short." }],
                "quiet": { "from": "23:00", "to": "07:00" } }),
        )
        .await;
    assert_eq!(text(&saved), "Saved.");
    let now = routines.routines().await.unwrap();
    assert_eq!(now.len(), 1);
    assert_eq!(now[0].at, "07:15");
    let quiet = routines.quiet().await.unwrap().unwrap();
    assert_eq!((quiet.from.as_str(), quiet.to.as_str()), ("23:00", "07:00"));
    let bad = app
        .call_tool(
            "set_routines",
            json!({ "routines": [{ "at": "7:15", "what": "x" }] }),
        )
        .await;
    assert_eq!(
        bad.is_error,
        Some(true),
        "a time not written HH:MM is refused"
    );
    assert_eq!(routines.routines().await.unwrap()[0].at, "07:15");
}

#[tokio::test]
async fn set_routines_keeps_a_weekly_routine_on_its_day() {
    let app = TestApp::new().await;
    let routines = app.state.routines().unwrap();
    let saved = app
        .call_tool(
            "set_routines",
            json!({ "routines": [
                { "at": "08:30", "what": "Morning brief." },
                { "at": "20:00", "what": "The weekly meeting.", "day": 6 }
            ] }),
        )
        .await;
    assert_eq!(text(&saved), "Saved.");
    let now = routines.routines().await.unwrap();
    assert_eq!(now[0].day, None, "a routine with no day runs every day");
    assert_eq!(now[1].day, Some(6), "a weekly routine keeps its weekday");
    let bad = app
        .call_tool(
            "set_routines",
            json!({ "routines": [{ "at": "08:30", "what": "x", "day": 7 }] }),
        )
        .await;
    assert_eq!(bad.is_error, Some(true), "a weekday past 6 is refused");
    assert_eq!(routines.routines().await.unwrap().len(), 2);
}

#[expect(
    clippy::panic,
    reason = "test helper fails loudly on non-JSON tool output"
)]
fn json_text(result: &opensecond_api::mcp::CallToolResult) -> Value {
    serde_json::from_str(text(result))
        .unwrap_or_else(|e| panic!("expected JSON text ({e}): {}", text(result)))
}

#[expect(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    reason = "SSE test helper asserts stream frames arrive cleanly"
)]
async fn next_rooms_event(body: &mut Body, buffer: &mut String) -> RoomsEvent {
    loop {
        if let Some(end) = buffer.find("\n\n") {
            let block: String = buffer.drain(..end + 2).collect();
            let mut event_name = None;
            let mut data_lines = Vec::new();
            for line in block.lines() {
                if let Some(name) = line.strip_prefix("event: ") {
                    event_name = Some(name.trim().to_owned());
                } else if let Some(data) = line.strip_prefix("data: ") {
                    data_lines.push(data);
                }
            }
            if event_name.as_deref() == Some(ROOMS_EVENT) && !data_lines.is_empty() {
                let raw = data_lines.join("\n");
                return serde_json::from_str(&raw)
                    .unwrap_or_else(|e| panic!("invalid RoomsEvent ({e}): {raw}"));
            }
            continue;
        }
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .expect("SSE frame within 5s")
            .expect("SSE stream open")
            .expect("SSE frame");
        if let Ok(chunk) = frame.into_data() {
            buffer.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }
}

#[expect(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "SSE test helper awaits initial snapshot"
)]
async fn wait_snapshot(body: &mut Body, buffer: &mut String) {
    loop {
        if let Some(end) = buffer.find("\n\n") {
            let block: String = buffer.drain(..end + 2).collect();
            if block.lines().any(|line| line == "event: snapshot") {
                return;
            }
            continue;
        }
        let frame = tokio::time::timeout(Duration::from_secs(5), body.frame())
            .await
            .expect("initial snapshot within 5s")
            .expect("SSE stream open")
            .expect("SSE frame");
        if let Ok(chunk) = frame.into_data() {
            buffer.push_str(std::str::from_utf8(&chunk).unwrap());
        }
    }
}

async fn fetch_state(app: &TestApp, session: &Session) -> State {
    let answer = app.call(Call::get(paths::STATE).token(session)).await;
    assert_eq!(answer.status, 200, "{}", answer.text);
    answer.read_as()
}

#[expect(clippy::unwrap_used, reason = "test fixture creation helper")]
async fn create_project(
    db: &opensecond_db::Database,
    now: jiff::Timestamp,
    name: &str,
) -> opensecond_core::task::ProjectId {
    db.projects()
        .set(
            None,
            ProjectChange {
                name: Some(name.to_owned()),
                ..Default::default()
            },
            now,
        )
        .await
        .unwrap()
}

#[tokio::test]
async fn room_create_links_projects_handles_duplicates_and_updates_state() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let session = app.sign_in().await;

    let web = create_project(&db, app.clock_now(), "WebApp").await;
    let infra = create_project(&db, app.clock_now(), "Infra").await;

    // Standalone create trims whitespace and logs activity.
    let design = app
        .call_tool("room_create", json!({ "name": "  Design  " }))
        .await;
    assert_ne!(design.is_error, Some(true), "{}", text(&design));
    let design_json = json_text(&design);
    assert_eq!(design_json["name"], "Design");
    assert_eq!(design_json["archived"], false);
    assert_eq!(design_json["target"], "auto");
    let design_id = design_json["id"].as_i64().unwrap();

    // Linked by project_id and by project name (case-insensitive), keeping custom room names.
    let frontend = app
        .call_tool(
            "room_create",
            json!({ "name": "Frontend", "project_id": web.get() }),
        )
        .await;
    assert_ne!(frontend.is_error, Some(true), "{}", text(&frontend));
    let frontend_json = json_text(&frontend);
    assert_eq!(frontend_json["project"], web.get());
    assert_eq!(frontend_json["projectName"], "WebApp");

    let ops = app
        .call_tool("room_create", json!({ "name": "Ops", "project": "infra" }))
        .await;
    assert_ne!(ops.is_error, Some(true), "{}", text(&ops));
    assert_eq!(json_text(&ops)["project"], infra.get());

    // Duplicate names (case-insensitive, trimmed, and Main) are refused with room id.
    for dup_name in ["design", "  DESIGN  ", "Main", " main "] {
        let dup = app
            .call_tool("room_create", json!({ "name": dup_name }))
            .await;
        assert_eq!(dup.is_error, Some(true), "{dup_name}");
        let msg = text(&dup);
        assert!(msg.contains("already exists"), "{dup_name}: {msg}");
        if dup_name.trim().eq_ignore_ascii_case("design") {
            assert!(msg.contains(&format!("#{design_id}")), "{msg}");
        }
    }

    let state = fetch_state(&app, &session).await;
    let frontend_row = state
        .rooms
        .iter()
        .find(|r| r.name == "Frontend")
        .expect("Frontend in state");
    assert_eq!(
        frontend_row
            .project
            .map(opensecond_api::ids::ProjectId::get),
        Some(web.get())
    );
    assert!(frontend_row.active);
    assert!(
        state
            .did
            .iter()
            .any(|line| line.text == format!("Created room \"Design\" (#{design_id})"))
    );
}

#[tokio::test]
async fn room_create_configures_hut_targets_and_refuses_bad_inputs_without_orphans() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let session = app.sign_in().await;
    let web = create_project(&db, app.clock_now(), "WebApp").await;

    // Error when cwd given with zero runner huts configured (leaves no orphan room).
    let before_count = db.rooms().owners().await.unwrap().len();
    let no_hut = app
        .call_tool(
            "room_create",
            json!({ "name": "OrphanCheck", "cwd": "~/api" }),
        )
        .await;
    assert_eq!(no_hut.is_error, Some(true));
    assert!(
        text(&no_hut).contains("no runner huts"),
        "{}",
        text(&no_hut)
    );
    assert_eq!(db.rooms().owners().await.unwrap().len(), before_count);

    // Configure one runner hut: cwd alone auto-selects it, explicit pin + worktree works too.
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    let auto_hut = app
        .call_tool("room_create", json!({ "name": "API", "cwd": "~/api" }))
        .await;
    assert_ne!(auto_hut.is_error, Some(true), "{}", text(&auto_hut));
    let auto_hut_id = json_text(&auto_hut)["id"].as_i64().unwrap();
    let page: RoomTargetPage = app
        .call(
            Call::get(&paths::room_target(opensecond_api::ids::RoomId::new(
                auto_hut_id,
            )))
            .token(&session),
        )
        .await
        .read_as();
    assert_eq!(
        page.target,
        RoomTarget::Pinned(opensecond_api::room_target::PinnedTarget {
            machine: opensecond_api::ids::MachineId::from("box"),
            cwd: "~/api".to_owned(),
            worktree: false,
        })
    );

    let explicit_hut = app
        .call_tool(
            "room_create",
            json!({ "name": "Kernel", "machine": "box", "cwd": "~/kernel", "worktree": true }),
        )
        .await;
    assert_ne!(explicit_hut.is_error, Some(true), "{}", text(&explicit_hut));
    assert_eq!(json_text(&explicit_hut)["target"]["worktree"], true);

    // Multiple huts without `machine`, unknown hut, blank cwd, bad project, bad name: no orphans.
    app.runners.on(&[
        ("box", "Workstation", "tok-box"),
        ("laptop", "Laptop", "tok-laptop"),
    ]);
    let count_before_bad = db.rooms().owners().await.unwrap().len();
    for (args, expected_part) in [
        (json!({ "name": "   " }), "empty"),
        (json!({ "name": "Bad\nName" }), "control"),
        (json!({ "name": "Bad1", "project_id": 9999 }), "no project"),
        (json!({ "name": "Bad2", "project": "Ghost" }), "no project"),
        (
            json!({ "name": "Bad3", "project_id": web.get(), "project": "Infra" }),
            "different projects",
        ),
        (
            json!({ "name": "Bad4", "machine": "missing", "cwd": "~/x" }),
            "No runner called missing",
        ),
        (json!({ "name": "Bad5", "machine": "box" }), "Specify cwd"),
        (
            json!({ "name": "Bad6", "machine": "box", "cwd": "   " }),
            "Choose a folder",
        ),
        (
            json!({ "name": "Bad7", "cwd": "~/multi" }),
            "Multiple runner huts",
        ),
    ] {
        let refused = app.call_tool("room_create", args.clone()).await;
        assert_eq!(refused.is_error, Some(true), "{args}");
        assert!(
            text(&refused).contains(expected_part),
            "{args}: expected {expected_part:?} in {:?}",
            text(&refused)
        );
    }
    assert_eq!(db.rooms().owners().await.unwrap().len(), count_before_bad);
}

#[tokio::test]
async fn room_update_renames_and_links_or_unlinks_projects() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let web = create_project(&db, app.clock_now(), "WebApp").await;
    let api_proj = create_project(&db, app.clock_now(), "Platform").await;

    let created = app
        .call_tool("room_create", json!({ "name": "Scratch" }))
        .await;
    let scratch_id = json_text(&created)["id"].as_i64().unwrap();
    let other = app
        .call_tool("room_create", json!({ "name": "Other" }))
        .await;
    assert_ne!(other.is_error, Some(true));

    // Rename + case-only self-rename + collision refusal.
    let renamed = app
        .call_tool(
            "room_update",
            json!({ "room": scratch_id, "name": "Workbench" }),
        )
        .await;
    assert_ne!(renamed.is_error, Some(true), "{}", text(&renamed));
    assert_eq!(json_text(&renamed)["name"], "Workbench");

    let self_case = app
        .call_tool(
            "room_update",
            json!({ "room": "Workbench", "name": "workbench" }),
        )
        .await;
    assert_ne!(self_case.is_error, Some(true), "{}", text(&self_case));
    assert_eq!(json_text(&self_case)["name"], "workbench");

    let collide = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "name": "OTHER" }),
        )
        .await;
    assert_eq!(collide.is_error, Some(true));
    assert!(
        text(&collide).contains("already exists"),
        "{}",
        text(&collide)
    );

    // Link project, switch project, unlink project, and reject conflicting args.
    let linked = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "project": "WebApp" }),
        )
        .await;
    assert_eq!(json_text(&linked)["project"], web.get());

    let switched = app
        .call_tool(
            "room_update",
            json!({ "room": scratch_id.to_string(), "project_id": api_proj.get() }),
        )
        .await;
    assert_eq!(json_text(&switched)["project"], api_proj.get());
    assert_eq!(json_text(&switched)["projectName"], "Platform");

    let conflict_proj = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "project_id": null, "project": "WebApp" }),
        )
        .await;
    assert_eq!(conflict_proj.is_error, Some(true));
    assert!(text(&conflict_proj).contains("Conflicting project update"));

    let unlinked = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "project_id": null }),
        )
        .await;
    assert_ne!(unlinked.is_error, Some(true), "{}", text(&unlinked));
    assert!(json_text(&unlinked).get("project").is_none());
}

#[tokio::test]
async fn room_update_configures_and_clears_hut_targets_and_rejects_empty() {
    let app = TestApp::new().await;
    app.runners.on(&[
        ("box", "Workstation", "tok-box"),
        ("laptop", "Laptop", "tok-laptop"),
    ]);

    let created = app
        .call_tool("room_create", json!({ "name": "Workbench" }))
        .await;
    assert_ne!(created.is_error, Some(true), "{}", text(&created));

    // Pin target, update cwd preserving machine & worktree, then clear back to auto.
    let pinned = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "machine": "box", "cwd": "~/wb", "worktree": true }),
        )
        .await;
    assert_ne!(pinned.is_error, Some(true), "{}", text(&pinned));
    assert_eq!(json_text(&pinned)["target"]["machine"], "box");
    assert_eq!(json_text(&pinned)["target"]["cwd"], "~/wb");
    assert_eq!(json_text(&pinned)["target"]["worktree"], true);

    let cwd_only = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "cwd": "~/wb-v2" }),
        )
        .await;
    assert_ne!(cwd_only.is_error, Some(true), "{}", text(&cwd_only));
    assert_eq!(json_text(&cwd_only)["target"]["machine"], "box");
    assert_eq!(json_text(&cwd_only)["target"]["cwd"], "~/wb-v2");
    assert_eq!(json_text(&cwd_only)["target"]["worktree"], true);

    let conflict_target = app
        .call_tool(
            "room_update",
            json!({ "room": "workbench", "machine": null, "cwd": "~/x" }),
        )
        .await;
    assert_eq!(conflict_target.is_error, Some(true));
    assert!(text(&conflict_target).contains("Conflicting target update"));

    let cleared = app
        .call_tool("room_update", json!({ "room": "workbench", "cwd": null }))
        .await;
    assert_ne!(cleared.is_error, Some(true), "{}", text(&cleared));
    assert_eq!(json_text(&cleared)["target"], "auto");

    let empty = app
        .call_tool("room_update", json!({ "room": "workbench" }))
        .await;
    assert_eq!(empty.is_error, Some(true));
    assert!(text(&empty).contains("Specify at least one field"));
}

#[tokio::test]
async fn room_archive_and_restore_sync_state_and_switcher() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let session = app.sign_in().await;
    let proj = create_project(&db, app.clock_now(), "ActiveProj").await;

    let linked = app
        .call_tool(
            "room_create",
            json!({ "name": "Release", "project_id": proj.get() }),
        )
        .await;
    let release_id = json_text(&linked)["id"].as_i64().unwrap();

    // Archive project-linked room; project remains active, room shows archived in state & Switcher.
    let archived = app
        .call_tool("room_archive", json!({ "room": "Release" }))
        .await;
    assert_ne!(archived.is_error, Some(true), "{}", text(&archived));
    assert_eq!(json_text(&archived)["archived"], true);

    let state = fetch_state(&app, &session).await;
    let release_row = state
        .rooms
        .iter()
        .find(|r| r.id.get() == release_id)
        .expect("archived room row");
    assert!(!release_row.active);
    assert_eq!(release_row.status, ProjectStatus::Archived);
    assert_eq!(release_row.unread, 0);
    assert_eq!(release_row.needs, 0);
    let switcher = Switcher::new(&state.rooms);
    assert!(switcher.archived.iter().any(|r| r.id.get() == release_id));
    assert!(!switcher.open.iter().any(|r| r.id.get() == release_id));

    // Re-archiving an already-archived room succeeds cleanly.
    let again = app
        .call_tool("room_archive", json!({ "room": release_id }))
        .await;
    assert_ne!(again.is_error, Some(true), "{}", text(&again));
    assert!(
        json_text(&again)["message"]
            .as_str()
            .unwrap()
            .contains("already archived")
    );

    // Duplicate room_create against archived room points to restoring via room_update.
    let dup = app
        .call_tool("room_create", json!({ "name": "release" }))
        .await;
    assert_eq!(dup.is_error, Some(true));
    assert!(text(&dup).contains("archived: false"), "{}", text(&dup));

    // Restore via room_update.
    let restored = app
        .call_tool(
            "room_update",
            json!({ "room": "Release", "archived": false }),
        )
        .await;
    assert_ne!(restored.is_error, Some(true), "{}", text(&restored));
    assert_eq!(json_text(&restored)["archived"], false);
    let state_restored = fetch_state(&app, &session).await;
    let restored_row = state_restored
        .rooms
        .iter()
        .find(|r| r.id.get() == release_id)
        .unwrap();
    assert!(restored_row.active);
    assert_eq!(restored_row.status, ProjectStatus::Active);
}

#[tokio::test]
async fn room_management_refuses_main_and_missing_rooms() {
    let app = TestApp::new().await;
    app.runners.on(&[("box", "Workstation", "tok-box")]);
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let _proj = create_project(&db, app.clock_now(), "WebApp").await;

    for (args, expected) in [
        (
            json!({ "room": "Main", "name": "Home" }),
            "Main cannot be renamed.",
        ),
        (
            json!({ "room": "main", "project": "WebApp" }),
            "Main cannot be linked to a project.",
        ),
        (
            json!({ "room": 1, "machine": "box", "cwd": "~/x" }),
            "Main cannot be pinned to a hut.",
        ),
        (
            json!({ "room": "1", "archived": true }),
            "Main cannot be archived.",
        ),
    ] {
        let refused = app.call_tool("room_update", args.clone()).await;
        assert_eq!(refused.is_error, Some(true), "{args}");
        assert_eq!(text(&refused), expected, "{args}");
    }

    // Explicitly refuse archiving Main by name or id.
    for selector in [json!("Main"), json!("main"), json!("1"), json!(1)] {
        let refused = app
            .call_tool("room_archive", json!({ "room": selector }))
            .await;
        assert_eq!(refused.is_error, Some(true), "{selector}");
        assert_eq!(text(&refused), "Main cannot be archived.");
    }

    let missing = app
        .call_tool("room_archive", json!({ "room": "Nowhere" }))
        .await;
    assert_eq!(missing.is_error, Some(true));
    assert_eq!(text(&missing), "no room \"Nowhere\"");
}

#[tokio::test]
async fn room_management_refuses_family_thread_and_agent_rooms() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();

    // Refuse family room, task thread room, and configured non-main agent room.
    let family_room = db.family().home_room("sam", app.clock_now()).await.unwrap();
    let task = db
        .tasks()
        .create(
            NewTask {
                title: "Thread Task".to_owned(),
                ..NewTask::default()
            },
            opensecond_core::task::Who::Person,
            app.clock_now(),
        )
        .await
        .unwrap();
    let thread_room = db
        .rooms()
        .create_thread(
            opensecond_db::NewThreadRoom {
                parent: RoomId::MAIN,
                task: task.id,
                anchor: None,
                name: "Thread Task".to_owned(),
                project: None,
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let agent = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("helper").unwrap(),
                name: "Helper".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            app.clock_now(),
        )
        .await
        .unwrap();

    for (room_id, expected_err) in [
        (family_room.id, "Family rooms"),
        (thread_room.id, "Task threads"),
        (agent.dm_room_id.unwrap(), "Configured agent rooms"),
    ] {
        let arc_refused = app
            .call_tool("room_archive", json!({ "room": room_id.get() }))
            .await;
        assert_eq!(arc_refused.is_error, Some(true), "{room_id}");
        assert!(
            text(&arc_refused).contains(expected_err),
            "{room_id}: {}",
            text(&arc_refused)
        );
        let upd_refused = app
            .call_tool(
                "room_update",
                json!({ "room": room_id.get(), "name": "Renamed" }),
            )
            .await;
        assert_eq!(upd_refused.is_error, Some(true), "{room_id}");
        assert!(
            text(&upd_refused).contains(expected_err),
            "{room_id}: {}",
            text(&upd_refused)
        );
    }
}

#[tokio::test]
async fn room_management_broadcasts_live_rooms_sse_events_and_skips_noops_and_refusals() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let session = app.sign_in().await;
    let proj = db
        .projects()
        .set(
            None,
            ProjectChange {
                name: Some("Docs".to_owned()),
                ..Default::default()
            },
            app.clock_now(),
        )
        .await
        .unwrap();

    let sse_response = app
        .send(
            Call::get(paths::LIVE)
                .query("v=2&room=1")
                .token(&session)
                .request(),
        )
        .await;
    assert_eq!(sse_response.status(), 200);
    let mut sse_body = sse_response.into_body();
    let mut sse_buf = String::new();
    wait_snapshot(&mut sse_body, &mut sse_buf).await;

    // 1. Created
    let created = app
        .call_tool("room_create", json!({ "name": "Research" }))
        .await;
    assert_ne!(created.is_error, Some(true));
    let research_id = json_text(&created)["id"].as_i64().unwrap();
    let ev1 = next_rooms_event(&mut sse_body, &mut sse_buf).await;
    assert_eq!(ev1.room.get(), research_id);
    assert_eq!(ev1.kind, RoomsChangeKind::Created);
    assert_eq!(ev1.name, "Research");
    assert_eq!(ev1.project, None);
    assert!(!ev1.archived);

    // 2. Updated (rename + link project)
    let updated = app
        .call_tool(
            "room_update",
            json!({ "room": "Research", "name": "Deep Research", "project_id": proj.get() }),
        )
        .await;
    assert_ne!(updated.is_error, Some(true));
    let ev2 = next_rooms_event(&mut sse_body, &mut sse_buf).await;
    assert_eq!(ev2.room.get(), research_id);
    assert_eq!(ev2.kind, RoomsChangeKind::Updated);
    assert_eq!(ev2.name, "Deep Research");
    assert_eq!(
        ev2.project.map(opensecond_api::ids::ProjectId::get),
        Some(proj.get())
    );
    assert!(!ev2.archived);

    // 3. Archived
    let archived = app
        .call_tool("room_archive", json!({ "room": "Deep Research" }))
        .await;
    assert_ne!(archived.is_error, Some(true));
    let ev3 = next_rooms_event(&mut sse_body, &mut sse_buf).await;
    assert_eq!(ev3.room.get(), research_id);
    assert_eq!(ev3.kind, RoomsChangeKind::Archived);
    assert!(ev3.archived);

    // No-op re-archive and refused Main archive must NOT emit events before restore.
    let noop = app
        .call_tool("room_archive", json!({ "room": research_id }))
        .await;
    assert_ne!(noop.is_error, Some(true));
    let refused = app
        .call_tool("room_archive", json!({ "room": "Main" }))
        .await;
    assert_eq!(refused.is_error, Some(true));

    // 4. Restored
    let restored = app
        .call_tool(
            "room_update",
            json!({ "room": research_id, "archived": false }),
        )
        .await;
    assert_ne!(restored.is_error, Some(true));
    let ev4 = next_rooms_event(&mut sse_body, &mut sse_buf).await;
    assert_eq!(ev4.room.get(), research_id);
    assert_eq!(ev4.kind, RoomsChangeKind::Restored);
    assert!(!ev4.archived);
}

#[tokio::test]
async fn room_management_tools_are_listed_in_standard_and_flat_modes_and_excluded_from_agents() {
    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();

    // Standard tools/list
    let list: ToolsList = serde_json::from_value(
        app.rpc("tools/list", json!({}))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    for tool_name in ["room_create", "room_update", "room_archive"] {
        assert!(
            list.tools.iter().any(|tool| tool.name == tool_name),
            "{tool_name} missing from tools/list"
        );
    }

    // Flat tools/list (`x-opensecond-schemas: flat`)
    let token = app.issue_room_token(RoomId::MAIN).await;
    let flat_reply = app
        .call(
            Call::post(paths::MCP_ROOM)
                .header("authorization", &format!("Bearer {}", token.as_str()))
                .header("accept", "application/json, text/event-stream")
                .header(FLAT_HEADER, "flat")
                .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {} })),
        )
        .await;
    assert_eq!(flat_reply.status, 200);
    let flat_list: ToolsList =
        serde_json::from_value(flat_reply.read_as::<RpcResponse>().result.unwrap()).unwrap();
    for tool_name in ["room_create", "room_update", "room_archive"] {
        let tool = flat_list
            .tools
            .iter()
            .find(|t| t.name == tool_name)
            .unwrap_or_else(|| panic!("{tool_name} missing from flat tools/list"));
        let schema_text = tool.input_schema.to_string();
        assert!(!schema_text.contains("$ref"), "{tool_name}: {schema_text}");
        assert!(!schema_text.contains("$defs"), "{tool_name}: {schema_text}");
        assert!(!schema_text.contains("oneOf"), "{tool_name}: {schema_text}");
        assert!(!schema_text.contains("anyOf"), "{tool_name}: {schema_text}");
    }

    // Configured non-main agent room never receives room management tools.
    let agent = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("support").unwrap(),
                name: "Support".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            app.clock_now(),
        )
        .await
        .unwrap();
    let agent_list: ToolsList = serde_json::from_value(
        app.rpc_in(agent.dm_room_id.unwrap(), "tools/list", json!({}))
            .await
            .read_as::<RpcResponse>()
            .result
            .unwrap(),
    )
    .unwrap();
    for tool_name in ["room_create", "room_update", "room_archive"] {
        assert!(
            !agent_list.tools.iter().any(|t| t.name == tool_name),
            "{tool_name} leaked to agent room"
        );
        let denied = app
            .call_tool_in(agent.dm_room_id.unwrap(), tool_name, json!({}))
            .await;
        assert_eq!(denied.is_error, Some(true), "{tool_name}");
    }
}

#[tokio::test]
async fn rooms_tool_formats_agent_display_names_and_falls_back_for_legacy_rows() {
    use opensecond_core::message::{Author, NewMessage};

    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let architect = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("architect").unwrap(),
                name: "Architect".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();
    let designer = db
        .agents()
        .create_in_new_room(
            &Agent {
                id: AgentId::parse("designer").unwrap(),
                name: "Product Designer".to_owned(),
                dm_room_id: Some(RoomId::MAIN),
                ..Agent::main()
            },
            now,
        )
        .await
        .unwrap();

    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::User,
                text: "Kickoff".to_owned(),
                reply_to: None,
            },
            now,
        )
        .await
        .unwrap();
    for (agent, body) in [
        (Some(&architect.id), "Use strict boundaries."),
        (Some(&designer.id), "Frames are ready."),
        (Some(&AgentId::MAIN), "Coordinating next steps."),
        (None, "Legacy reply."),
    ] {
        let new = NewMessage {
            room: RoomId::MAIN,
            author: Author::Assistant,
            text: body.to_owned(),
            reply_to: None,
        };
        if let Some(id) = agent {
            db.messages()
                .append_attributed(new, Some(id), 1, None, now)
                .await
                .unwrap();
        } else {
            // Simulate a pre-invariant legacy row whose `author_agent_id` is NULL.
            let stored = db
                .messages()
                .append_attributed(new, Some(&AgentId::MAIN), 1, None, now)
                .await
                .unwrap();
            let conn = sea_orm::Database::connect(app.url.as_str()).await.unwrap();
            sea_orm::ConnectionTrait::execute_raw(
                &conn,
                sea_orm::Statement::from_sql_and_values(
                    sea_orm::DatabaseBackend::Sqlite,
                    "UPDATE messages SET author_agent_id = NULL WHERE id = ?",
                    vec![stored.id.get().into()],
                ),
            )
            .await
            .unwrap();
            conn.close().await.unwrap();
        }
    }

    let rooms = app.call_tool("rooms", json!({ "room": "Main" })).await;
    let said = text(&rooms);
    for expected in [
        "] Owner: Kickoff",
        "] Architect: Use strict boundaries.",
        "] Product Designer: Frames are ready.",
        "] Main: Coordinating next steps.",
        "] Assistant: Legacy reply.",
    ] {
        assert!(said.contains(expected), "missing {expected:?} in:\n{said}");
    }
}

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "verifies explicit space_id, validation, inheritance, ambiguity, and room_update moves"
)]
async fn room_create_and_update_support_space_id_and_project_space_inheritance() {
    use opensecond_core::SpaceId;
    use opensecond_db::NewSpace;

    let app = TestApp::new().await;
    let db = opensecond_db::Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();
    let space_a = db
        .spaces()
        .create(
            &NewSpace {
                name: "Workspace Alpha".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap()
        .id;
    let space_b = db
        .spaces()
        .create(
            &NewSpace {
                name: "Workspace Beta".to_owned(),
                slug: None,
                description: None,
                accent: None,
                default_model: None,
            },
            now,
        )
        .await
        .unwrap()
        .id;
    let atlas = create_project(&db, now, "Project Atlas").await;
    let beacon = create_project(&db, now, "Project Beacon").await;

    // Invalid and nonexistent space_id values are rejected cleanly.
    for bad in [0_i64, -1_i64, 999_999_i64] {
        let res = app
            .call_tool(
                "room_create",
                json!({ "name": "BadSpace", "space_id": bad }),
            )
            .await;
        assert_eq!(res.is_error, Some(true), "space_id={bad}: {}", text(&res));
    }

    // Explicit space_id places the new room in that Space.
    let first_atlas = app
        .call_tool(
            "room_create",
            json!({
                "name": "Atlas Core",
                "project_id": atlas.get(),
                "space_id": space_a.get(),
            }),
        )
        .await;
    assert_ne!(first_atlas.is_error, Some(true), "{}", text(&first_atlas));
    let first_atlas_json = json_text(&first_atlas);
    let first_atlas_id = RoomId::new(first_atlas_json["id"].as_i64().unwrap());
    assert_eq!(first_atlas_json["spaceId"], space_a.get());
    assert_eq!(
        db.rooms().space_of(first_atlas_id).await.unwrap(),
        Some(space_a)
    );

    // Archived room in space_b does not block inheritance from the sole active room in space_a.
    let archived_atlas = app
        .call_tool(
            "room_create",
            json!({
                "name": "Atlas Archive",
                "project_id": atlas.get(),
                "space_id": space_b.get(),
            }),
        )
        .await;
    assert_ne!(
        archived_atlas.is_error,
        Some(true),
        "{}",
        text(&archived_atlas)
    );
    let archived_id = json_text(&archived_atlas)["id"].as_i64().unwrap();
    let arch = app
        .call_tool("room_archive", json!({ "room": archived_id }))
        .await;
    assert_ne!(arch.is_error, Some(true), "{}", text(&arch));

    // Omitting space_id with project_id inherits space_a when active rooms agree on space_a.
    let inherited = app
        .call_tool(
            "room_create",
            json!({ "name": "Atlas Followup", "project_id": atlas.get() }),
        )
        .await;
    assert_ne!(inherited.is_error, Some(true), "{}", text(&inherited));
    let inherited_json = json_text(&inherited);
    let inherited_id = RoomId::new(inherited_json["id"].as_i64().unwrap());
    assert_eq!(inherited_json["spaceId"], space_a.get());
    assert_eq!(
        db.rooms().space_of(inherited_id).await.unwrap(),
        Some(space_a)
    );

    // When active rooms for a project span multiple Spaces, omitted space_id defaults to Personal.
    for (name, space) in [("Beacon Alpha", space_a), ("Beacon Beta", space_b)] {
        let res = app
            .call_tool(
                "room_create",
                json!({
                    "name": name,
                    "project_id": beacon.get(),
                    "space_id": space.get(),
                }),
            )
            .await;
        assert_ne!(res.is_error, Some(true), "{}", text(&res));
    }
    let ambiguous = app
        .call_tool(
            "room_create",
            json!({ "name": "Beacon General", "project_id": beacon.get() }),
        )
        .await;
    assert_ne!(ambiguous.is_error, Some(true), "{}", text(&ambiguous));
    let ambiguous_json = json_text(&ambiguous);
    let ambiguous_id = RoomId::new(ambiguous_json["id"].as_i64().unwrap());
    assert_eq!(ambiguous_json["spaceId"], SpaceId::PERSONAL.get());
    assert_eq!(
        db.rooms().space_of(ambiguous_id).await.unwrap(),
        Some(SpaceId::PERSONAL)
    );

    // room_update rejects invalid space_id and moves a room across Spaces when valid.
    let bad_update = app
        .call_tool(
            "room_update",
            json!({ "room": inherited_id.get(), "space_id": 0 }),
        )
        .await;
    assert_eq!(bad_update.is_error, Some(true), "{}", text(&bad_update));

    let moved = app
        .call_tool(
            "room_update",
            json!({ "room": inherited_id.get(), "space_id": space_b.get() }),
        )
        .await;
    assert_ne!(moved.is_error, Some(true), "{}", text(&moved));
    assert_eq!(json_text(&moved)["spaceId"], space_b.get());
    assert_eq!(
        db.rooms().space_of(inherited_id).await.unwrap(),
        Some(space_b)
    );
}
