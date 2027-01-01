//! Core `close_stale::run` integration tests: closes stale open runs (`ended IS NULL`) on Core
//! `runs`, supports `--dry-run` without mutating rows, and is idempotent on repeat runs.

use opensecond_core::task::TaskId;
use opensecond_core::task::live::{NewRun, RunKind};
use opensecond_db::Database;
use opensecond_server::config::{CloseStaleConfig, DatabaseConfig};

use crate::common::TestApp;

#[tokio::test]
#[expect(
    clippy::too_many_lines,
    reason = "end-to-end close-stale dry-run, apply, and idempotency test"
)]
async fn close_stale_dry_run_and_apply_closes_open_core_runs_idempotently() {
    let app = TestApp::new().await;
    let db = Database::connect(&app.url).await.unwrap();
    let now = app.clock_now();

    let r1 = db
        .runs()
        .open(
            NewRun {
                task: TaskId::new(1),
                machine: "box".to_owned(),
                thread: "r-stale-1".to_owned(),
                kind: RunKind::Thread,
                asked: Some("Run check".to_owned()),
                started: true,
            },
            now,
        )
        .await
        .unwrap();
    let r2 = db
        .runs()
        .open(
            NewRun {
                task: TaskId::new(2),
                machine: "box".to_owned(),
                thread: "r-stale-2".to_owned(),
                kind: RunKind::Thread,
                asked: Some("Run check 2".to_owned()),
                started: true,
            },
            now,
        )
        .await
        .unwrap();
    assert_eq!(db.runs().open_all().await.unwrap().len(), 2);

    // Dry run reports 2 without closing them.
    let mut dry_out = Vec::new();
    opensecond_server::close_stale::run(
        &CloseStaleConfig {
            database: DatabaseConfig {
                url: app.url.clone(),
            },
            dry_run: true,
            sample: 10,
            tasks: Vec::new(),
        },
        &mut dry_out,
    )
    .await
    .unwrap();
    let dry_text = String::from_utf8(dry_out).unwrap();
    assert!(
        dry_text.contains("would close 2 stale run(s)"),
        "{dry_text}"
    );
    assert_eq!(db.runs().open_all().await.unwrap().len(), 2);

    // Real run closes both runs with outcome "lost".
    let mut out = Vec::new();
    opensecond_server::close_stale::run(
        &CloseStaleConfig {
            database: DatabaseConfig {
                url: app.url.clone(),
            },
            dry_run: false,
            sample: 10,
            tasks: Vec::new(),
        },
        &mut out,
    )
    .await
    .unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("closed 2 stale run(s)"), "{text}");
    assert_eq!(db.runs().open_all().await.unwrap().len(), 0);
    assert_eq!(
        db.runs()
            .get(r1.id)
            .await
            .unwrap()
            .unwrap()
            .outcome
            .as_deref(),
        Some("lost")
    );
    assert_eq!(
        db.runs()
            .get(r2.id)
            .await
            .unwrap()
            .unwrap()
            .outcome
            .as_deref(),
        Some("lost")
    );

    // Second run is a clean no-op.
    let mut second_out = Vec::new();
    opensecond_server::close_stale::run(
        &CloseStaleConfig {
            database: DatabaseConfig {
                url: app.url.clone(),
            },
            dry_run: false,
            sample: 10,
            tasks: Vec::new(),
        },
        &mut second_out,
    )
    .await
    .unwrap();
    assert!(
        String::from_utf8(second_out)
            .unwrap()
            .contains("closed 0 stale run(s)")
    );
    db.close().await.unwrap();
}
