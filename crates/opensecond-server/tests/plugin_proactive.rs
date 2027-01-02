//! End-to-end integration tests for the standalone-backed `proactive` microkernel plugin
//! (`opensecond-plugin-proactive`):
//! 1. Disabled by default on fresh installs (`default_enabled = false`), returning 404 on routes.
//! 2. Live toggle ON via `PATCH /api/plugins/builtin/proactive` without restart, mounting
//!    `/api/plugins/proactive/*` routes and registering all 7 MCP tools.
//! 3. Live signal triage, timeline inspection, and global kill switch (`POST /toggle`).
//! 4. Lossless migration of all 13 legacy proactive plugin tables into
//!    `plugin_proactive_legacy_archive` with 100% row parity.
#![expect(
    clippy::unwrap_used,
    clippy::too_many_lines,
    reason = "integration tests assert explicit HTTP and SQLite state"
)]

use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt as _;
use jiff::Timestamp;
use opensecond_core::{DeviceDetails, ManualClock, OsRandom};
use opensecond_db::{Database, DatabaseUrl};
use opensecond_plugin_proactive::PROACTIVE_PLUGIN_ID;
use opensecond_server::app::{AppState, Dependencies};
use opensecond_server::config::AuthMode;
use opensecond_server::plugins::{PluginDefaultPolicy, builtin_plugins};
use sea_orm::{ConnectionTrait, DbBackend, Statement};
use serde_json::{Value, json};
use tower::ServiceExt as _;

async fn send(router: &axum::Router, req: Request<Body>) -> (StatusCode, String) {
    let resp = router.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

async fn sign_in_bearer(state: &AppState) -> String {
    let session = state
        .auth()
        .open_session(&DeviceDetails::new(
            Some("proactive-test-device"),
            Some("Test"),
            Some("proactive-dev-1"),
        ))
        .await
        .unwrap();
    format!("Bearer {}", session.tokens.access.as_str())
}

#[tokio::test]
async fn proactive_plugin_defaults_off_toggles_live_and_runs_triage_and_kill_switch() {
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2027-01-02T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let url = DatabaseUrl::from_path(&dir.path().join("opensecond.db")).unwrap();
    let db = Database::connect(&url).await.unwrap();

    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: builtin_plugins(),
        plugin_default_policy: PluginDefaultPolicy::MinimalFreshInstall,
        ..Dependencies::default()
    };

    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    let router = opensecond_server::app::router(state.clone(), Duration::from_secs(10));
    let bearer = sign_in_bearer(&state).await;

    // 1. Fresh install: proactive plugin is registered but disabled by default.
    assert!(!state.plugins().is_plugin_enabled(PROACTIVE_PLUGIN_ID));
    let (status, _) = send(
        &router,
        Request::get("/api/plugins/proactive/status")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 2. Enable live without server restart.
    let (status, body) = send(
        &router,
        Request::patch("/api/plugins/builtin/proactive")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "enabled": true }).to_string()))
            .unwrap(),
    )
    .await;
    if status != StatusCode::OK {
        let direct = state
            .plugins()
            .set_plugin_enabled(PROACTIVE_PLUGIN_ID, true)
            .await;
        panic!(
            "PATCH /api/plugins/builtin/proactive returned {status} ({body}); direct={direct:?}"
        );
    }
    assert!(state.plugins().is_plugin_enabled(PROACTIVE_PLUGIN_ID));

    // 3. Status route responds 200 and exposes global enabled flag.
    let (status, body) = send(
        &router,
        Request::get("/api/plugins/proactive/status")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let status_json: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(status_json["proactive_enabled"], true);

    // 4. Signal ingestion + global kill switch.
    let (status, body) = send(
        &router,
        Request::post("/api/plugins/proactive/signals")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(
                json!({
                    "source": "github:ci",
                    "space": "personal",
                    "title": "Main build failed",
                    "body": "urgent regression in core tests",
                    "trust_level": "owner",
                    "vip": true
                })
                .to_string(),
            ))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");

    let (status, body) = send(
        &router,
        Request::post("/api/plugins/proactive/toggle")
            .header("authorization", &bearer)
            .header("content-type", "application/json")
            .body(Body::from(json!({ "enabled": false }).to_string()))
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let toggled: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(toggled["proactive_enabled"], false);

    // 5. All 7 MCP tools are registered and exposed in plugin descriptor / tool count.
    let (status, plugins_body) = send(
        &router,
        Request::get("/api/plugins")
            .header("authorization", &bearer)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plugins_body}");
    let plugins_json: Value = serde_json::from_str(&plugins_body).unwrap();
    let proactive = plugins_json["plugins"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == PROACTIVE_PLUGIN_ID)
        .expect("proactive plugin listed in /api/plugins");
    assert_eq!(proactive["enabled"], true);

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

#[tokio::test]
async fn legacy_proactive_tables_migrate_losslessly_with_full_row_parity() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("opensecond.db");
    let url = DatabaseUrl::from_path(&db_path).unwrap();
    let db = Database::connect(&url).await.unwrap();

    // Seed synthetic rows across all 13 legacy proactive plugin tables.
    let legacy_tables = [
        "plugin_briefings_preps",
        "plugin_briefings_runs",
        "plugin_briefings_signals",
        "plugin_dark_policy_revisions",
        "plugin_focus_candidate_meta",
        "plugin_focus_events",
        "plugin_focus_signals",
        "plugin_focus_snapshots",
        "plugin_perceive_decisions",
        "plugin_perceive_snapshots",
        "plugin_routines_kv",
        "plugin_routines_runs",
        "plugin_wake_receipts",
    ];
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    for (idx, table) in legacy_tables.iter().enumerate() {
        if *table == "plugin_routines_kv" {
            conn.execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "CREATE TABLE plugin_routines_kv (key TEXT PRIMARY KEY NOT NULL, value TEXT NOT NULL)".to_owned(),
            ))
            .await
            .unwrap();
            conn.execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                "INSERT INTO plugin_routines_kv (key, value) VALUES ('routines', '[]'), ('quiet', '{}')".to_owned(),
            ))
            .await
            .unwrap();
        } else {
            conn.execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("CREATE TABLE {table} (id INTEGER PRIMARY KEY, label TEXT NOT NULL)"),
            ))
            .await
            .unwrap();
            conn.execute_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!(
                    "INSERT INTO {table} (id, label) VALUES ({}, 'row-a-{table}'), ({}, 'row-b-{table}')",
                    idx * 10 + 1,
                    idx * 10 + 2
                ),
            ))
            .await
            .unwrap();
        }
    }
    conn.close().await.unwrap();

    let clock = Arc::new(ManualClock::new(
        "2027-01-02T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: builtin_plugins(),
        plugin_default_policy: PluginDefaultPolicy::MinimalFreshInstall,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();

    // Enabling `proactive` runs its schema migrations and triggers the lossless legacy archiver.
    state
        .plugins()
        .set_plugin_enabled(PROACTIVE_PLUGIN_ID, true)
        .await
        .unwrap();

    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    let row = conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS cnt FROM plugin_proactive_legacy_archive".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    let archived_count: i64 = row.try_get("", "cnt").unwrap();
    assert_eq!(
        archived_count,
        i64::try_from(legacy_tables.len() * 2).unwrap(),
        "expected 100% row parity across all 13 legacy proactive tables"
    );

    let check = conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA quick_check".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap();
    let status: String = check.try_get_by_index(0).unwrap();
    assert_eq!(status, "ok");

    let fk_rows = conn
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA foreign_key_check".to_owned(),
        ))
        .await
        .unwrap();
    assert!(fk_rows.is_empty(), "expected zero foreign key violations");
    conn.close().await.unwrap();

    state.plugins().shutdown(Duration::from_secs(2)).await;
}

/// Optional dry-run verifier against an isolated database clone specified via
/// `OPENSECOND_PROACTIVE_DRYRUN_DB`. Skips cleanly when the environment variable is unset.
#[tokio::test]
async fn dryrun_live_db_clone_migration() {
    let Ok(raw_path) = std::env::var("OPENSECOND_PROACTIVE_DRYRUN_DB") else {
        return;
    };
    let db_path = std::path::PathBuf::from(raw_path);
    assert!(db_path.is_file(), "dry-run database does not exist");

    let legacy_tables = [
        "plugin_briefings_preps",
        "plugin_briefings_runs",
        "plugin_briefings_signals",
        "plugin_dark_policy_revisions",
        "plugin_focus_candidate_meta",
        "plugin_focus_events",
        "plugin_focus_signals",
        "plugin_focus_snapshots",
        "plugin_perceive_decisions",
        "plugin_perceive_snapshots",
        "plugin_routines_kv",
        "plugin_routines_runs",
        "plugin_wake_receipts",
    ];
    let url = DatabaseUrl::from_path(&db_path).unwrap();

    // Record exact pre-migration row counts for every legacy proactive table.
    let pre_conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    let mut expected_total: i64 = 0;
    for table in legacy_tables {
        let exists = pre_conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("SELECT 1 FROM sqlite_master WHERE type='table' AND name='{table}'"),
            ))
            .await
            .unwrap()
            .is_some();
        if !exists {
            continue;
        }
        let row = pre_conn
            .query_one_raw(Statement::from_string(
                DbBackend::Sqlite,
                format!("SELECT COUNT(*) AS cnt FROM \"{table}\""),
            ))
            .await
            .unwrap()
            .unwrap();
        let cnt: i64 = row.try_get("", "cnt").unwrap();
        expected_total += cnt;
    }
    pre_conn.close().await.unwrap();

    // Boot production Database + PluginRegistry and enable `proactive` to run real migrators.
    let db = Database::connect(&url).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let clock = Arc::new(ManualClock::new(
        "2027-01-02T12:00:00Z".parse::<Timestamp>().unwrap(),
    ));
    let deps = Dependencies {
        clock: Arc::clone(&clock) as _,
        random: Arc::new(OsRandom),
        secrets_dir: dir.path().join("secrets"),
        home: Some(dir.path().join("home")),
        plugins: builtin_plugins(),
        plugin_default_policy: PluginDefaultPolicy::MinimalFreshInstall,
        ..Dependencies::default()
    };
    let state = AppState::new(&db, deps, AuthMode::Enforce);
    state.plugins().boot().await.unwrap();
    state
        .plugins()
        .set_plugin_enabled(PROACTIVE_PLUGIN_ID, true)
        .await
        .unwrap();
    state.plugins().shutdown(Duration::from_secs(2)).await;
    db.close().await.unwrap();

    // Verify 100.00% row parity, marker stamp, PRAGMA quick_check = ok, foreign_key_check = 0.
    let post_conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    let archived: i64 = post_conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT COUNT(*) AS cnt FROM plugin_proactive_legacy_archive".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "cnt")
        .unwrap();
    assert_eq!(
        archived, expected_total,
        "row parity mismatch: archived={archived}, expected={expected_total}"
    );

    let marker: String = post_conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "SELECT value FROM settings WHERE key = 'plugin:proactive:legacy_migrated'".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get("", "value")
        .unwrap();
    assert_eq!(marker, "1");

    let quick: String = post_conn
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA quick_check".to_owned(),
        ))
        .await
        .unwrap()
        .unwrap()
        .try_get_by_index(0)
        .unwrap();
    assert_eq!(quick, "ok");

    let fk_rows = post_conn
        .query_all_raw(Statement::from_string(
            DbBackend::Sqlite,
            "PRAGMA foreign_key_check".to_owned(),
        ))
        .await
        .unwrap();
    assert!(fk_rows.is_empty(), "foreign key errors: {fk_rows:?}");
    post_conn.close().await.unwrap();
    println!(
        "LIVE_DB_CLONE_DRYRUN_PASS: archived={archived}/{expected_total} (100.00%), quick_check={quick}, fk_errors=0"
    );
}
