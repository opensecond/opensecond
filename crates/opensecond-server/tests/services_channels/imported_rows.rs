//! What an import brings in, as the routes serve it: legacy project and task rows migrated into
//! `opensecond-plugin-tasks`, Core rooms and `lastCall` on `/api/state`, and task detail/list
//! projections on `/api/tasks` and `/api/tasks/{id}`. The rows are written the way an import
//! writes them, in the wire shapes, on invented data.
#![expect(
    clippy::unwrap_used,
    clippy::panic,
    reason = "test helpers: a failure here fails the test that called them"
)]

use opensecond_core::task::Owner;
use opensecond_db::Database;
use sea_orm::ConnectionTrait;
use serde_json::Value;

use crate::common::{Call, TestApp};

/// Writes `statements` into the app's database, as an import does before the server starts.
async fn write(app: &TestApp, statements: &[&str]) {
    let conn = sea_orm::Database::connect(app.url.as_str()).await.unwrap();
    for statement in statements {
        conn.execute_unprepared(statement)
            .await
            .unwrap_or_else(|error| panic!("{statement}: {error}"));
    }
    conn.close().await.unwrap();
}

/// The room `id` in the state's `rooms`.
fn room(state: &Value, id: i64) -> &Value {
    state["rooms"]
        .as_array()
        .unwrap()
        .iter()
        .find(|room| room["id"] == id)
        .unwrap_or_else(|| panic!("room {id} is not in the state"))
}

/// The task `id` in `state["pluginState"]["tasks"]["tasks"]`.
fn plugin_task(state: &Value, id: i64) -> &Value {
    state["pluginState"]["tasks"]["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|task| task["task_id"] == id)
        .unwrap_or_else(|| panic!("task {id} is not in pluginState.tasks.tasks"))
}

/// The project `id` in `state["pluginState"]["tasks"]["projects"]`.
fn plugin_project(state: &Value, id: i64) -> &Value {
    state["pluginState"]["tasks"]["projects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|project| project["id"] == id)
        .unwrap_or_else(|| panic!("project {id} is not in pluginState.tasks.projects"))
}

const AT: &str = "2026-11-20T08:00:00.000Z";

async fn imported() -> TestApp {
    let app = TestApp::new().await;
    let ms = 1_795_651_200_000_i64;
    let (person, assistant) = (Owner::Person.as_str(), Owner::Assistant.as_str());
    let rows = [
        format!(
            "INSERT INTO projects (id, name, goal, status, created, updated) VALUES \
             (3, 'Garden', 2, 'active', {ms}, {ms}), (4, 'Old', NULL, 'archived', {ms}, {ms})"
        ),
        format!(
            "INSERT INTO rooms (id, name, created_at, project_id) VALUES \
             (2, 'Garden', {ms}, 3), (5, 'Old', {ms}, 4)"
        ),
        format!(
            "INSERT INTO rooms (id, name, created_at, project_id, parent, task, space_id, visibility, kind) VALUES \
             (107, 'Plant bulbs', {ms}, 3, 2, 7, 1, 'public', 'bounded'), \
             (108, 'Water them', {ms}, 3, 107, 8, 1, 'public', 'bounded'), \
             (109, 'Old ask', {ms}, 4, 5, 9, 1, 'public', 'bounded')"
        ),
        format!(
            "INSERT INTO thread_work (room_id, task_id, owner, status, pid, updated, requested, \
             requested_by, action, decision, parent_thread_id, assignee_kind, assignee_agent_id) VALUES \
             (107, 7, '{person}', 'waiting', 3, {ms}, \
              '{{\"at\":\"{AT}\",\"msg\":10,\"room\":2}}', \
              '{{\"who\":\"Someone\",\"at\":\"{AT}\",\"how\":\"named\"}}', 'Pick a spot', NULL, NULL, 'human', NULL), \
             (108, 8, '{assistant}', 'todo', 3, {ms}, NULL, NULL, NULL, NULL, 107, 'agent', 'main'), \
             (109, 9, '{person}', 'waiting', 4, {ms}, NULL, NULL, NULL, \
              '{{\"question\":\"Keep it?\",\"options\":[\"Yes\",\"No\"]}}', NULL, 'human', NULL)"
        ),
        "INSERT OR REPLACE INTO thread_work_seq (id, next_task_id) VALUES (1, 10)".to_owned(),
        format!(
            "INSERT INTO agents (id, task, run, key, tool_use, source, kind, name, part, state, \
             last, tokens, tools, account, machine, started, ended) VALUES \
             (4, 7, '4', 'th-1', NULL, 'worker', 'thread', 'Plant them', NULL, 'done', \
              NULL, 0, 0, NULL, 'build', {ms}, {ms})"
        ),
        format!(
            "INSERT INTO settings (key, value) VALUES \
             ('sendTaps', '{{\"7\":{{\"state\":\"sent\",\"at\":\"{AT}\",\"via\":\"Slack\",\"to\":\"Ada\"}}}}'), \
             ('lastCall', '{{\"report\":\"Ten minutes\",\"transcript\":\"Hello\"}}')"
        ),
        // Reset the one-time legacy bridge markers so the rows seeded above migrate into
        // `plugin_tasks_*` and `plugin:voice:*` just as they would on first boot of an upgraded
        // database.
        "DELETE FROM settings WHERE key IN ('plugin:tasks:legacy_migrated', 'plugin:voice:legacy_migrated')".to_owned(),
    ];
    write(&app, &rows.iter().map(String::as_str).collect::<Vec<_>>()).await;
    let db = Database::connect(&app.url).await.unwrap();
    let report = db.migrate_legacy_tasks_to_plugin_tables().await.unwrap();
    assert!(!report.already_migrated);
    assert!(report.rows_copied >= 5, "{report:?}");
    let verticals = db
        .migrate_legacy_verticals_to_plugin_tables()
        .await
        .unwrap();
    assert!(
        verticals.migrated_plugins.iter().any(|id| id == "voice"),
        "{verticals:?}"
    );
    app
}

#[tokio::test]
async fn a_project_room_shows_its_project_and_the_asks_waiting_there() {
    let app = imported().await;
    let session = app.sign_in().await;
    let state = app
        .call(Call::get("/api/state").token(&session))
        .await
        .json();

    // Core rooms stay present on `/api/state` (with Core no longer serving legacy projects)
    // alongside `lastCall`.
    assert_eq!(room(&state, 2)["name"], "Garden");
    assert_eq!(room(&state, 5)["name"], "Old");
    assert_eq!(room(&state, 1)["project"], Value::Null);
    assert_eq!(state["lastCall"]["report"], "Ten minutes");

    // Migrated projects and waiting asks live in `opensecond-plugin-tasks`'s state slice.
    let garden = plugin_project(&state, 3);
    assert_eq!(garden["name"], "Garden");
    assert_eq!(garden["goal"], 2);
    assert_eq!(garden["status"], "active");

    let old = plugin_project(&state, 4);
    assert_eq!(old["name"], "Old");
    assert_eq!(old["status"], "archived");

    let ask_garden = plugin_task(&state, 7);
    assert_eq!(ask_garden["pid"], 3);
    assert_eq!(ask_garden["status"], "waiting");
    assert_eq!(ask_garden["action"], "Pick a spot");

    let ask_old = plugin_task(&state, 9);
    assert_eq!(ask_old["pid"], 4);
    assert_eq!(ask_old["status"], "waiting");
}

#[tokio::test]
async fn a_task_says_who_asked_for_it_and_what_its_send_card_came_to() {
    let app = imported().await;
    let session = app.sign_in().await;
    let state = app
        .call(Call::get("/api/state").token(&session))
        .await
        .json();

    // Migrated task rows in `pluginState.tasks` retain their raw request metadata and hierarchy.
    let asked = plugin_task(&state, 7);
    let requested: Value = serde_json::from_str(asked["requested"].as_str().unwrap()).unwrap();
    assert_eq!(
        requested,
        serde_json::json!({ "at": AT, "msg": 10, "room": 2 })
    );
    let requested_by: Value =
        serde_json::from_str(asked["requested_by"].as_str().unwrap()).unwrap();
    assert_eq!(requested_by["who"], "Someone");
    assert_eq!(requested_by["how"], "named");

    let sub = plugin_task(&state, 8);
    assert_eq!(sub["parent_thread_id"], 107);

    // `GET /api/tasks/7` and `GET /api/tasks` serve the migrated tasks, subtasks, and worker runs.
    let page = app
        .call(Call::get("/api/tasks/7").token(&session))
        .await
        .json();
    assert_eq!(page["id"], 7);
    assert_eq!(page["title"], "Plant bulbs");
    assert_eq!(page["project"], "Garden");
    assert_eq!(page["action"], "Pick a spot");
    assert_eq!(page["subtasks"][0]["id"], 8);
    let runs = page["runs"].as_array().unwrap();
    assert_eq!(runs.len(), 1);
    assert_eq!(
        (&runs[0]["id"], &runs[0]["kind"], &runs[0]["machine"]),
        (
            &Value::from(4),
            &Value::from("thread"),
            &Value::from("build")
        )
    );

    let listed = app
        .call(Call::get("/api/tasks").token(&session))
        .await
        .json();
    let in_list = listed["tasks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == 7)
        .unwrap();
    assert_eq!(in_list["project"], "Garden");
    assert_eq!(in_list["status"], "waiting");
}
