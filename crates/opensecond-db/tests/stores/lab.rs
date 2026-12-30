//! The Lab's core store against a real SQLite database: labels are kept one per receipt and
//! replaced, core wake counts reflect event messages and quiet-turn log lines, and
//! `LabStore::plugin_store` returns a namespace-isolated store.

use opensecond_db::SqlValue;

use crate::common::{at, database};

#[tokio::test]
async fn a_label_is_kept_once_per_receipt_and_replaced() {
    let (_dir, db) = database().await;
    let lab = db.lab();
    let first = lab
        .put_label("perceive:d-1", "right", Some("looks fine"), at(1))
        .await
        .unwrap();
    assert_eq!(first.verdict, "right");
    lab.put_label("focus:9", "wrong_cluster", None, at(2))
        .await
        .unwrap();
    let replaced = lab
        .put_label("perceive:d-1", "wrong_stay_quiet", None, at(3))
        .await
        .unwrap();
    assert_eq!(replaced.note, None);

    let labels = lab.labels(10).await.unwrap();
    assert_eq!(
        labels
            .iter()
            .map(|l| (l.receipt_id.as_str(), l.verdict.as_str()))
            .collect::<Vec<_>>(),
        [
            ("perceive:d-1", "wrong_stay_quiet"),
            ("focus:9", "wrong_cluster")
        ]
    );
    assert_eq!(labels[0].at, at(3));
    assert_eq!(lab.labels(1).await.unwrap().len(), 1);
    assert_eq!(lab.label_map().await.unwrap().len(), 2);
}

#[tokio::test]
async fn wake_counts_and_plugin_store_isolation() {
    let (_dir, db) = database().await;
    let lab = db.lab();

    let counts = lab.wake_counts(at(0), "Checked").await.unwrap();
    assert_eq!((counts.event_turns, counts.quiet_turns), (0, 0));

    db.log().add("Checked", at(10)).await.unwrap();
    let counts = lab.wake_counts(at(5), "Checked").await.unwrap();
    assert_eq!((counts.event_turns, counts.quiet_turns), (0, 1));
    let later = lab.wake_counts(at(11), "Checked").await.unwrap();
    assert_eq!((later.event_turns, later.quiet_turns), (0, 0));

    let store = lab.plugin_store("sample").unwrap();
    assert_eq!(store.plugin_id(), "sample");
    assert_eq!(store.table_prefix(), "plugin_sample_");
    store
        .execute(
            "CREATE TABLE plugin_sample_rows (id INTEGER PRIMARY KEY NOT NULL, note TEXT NOT NULL)",
            Vec::new(),
        )
        .await
        .unwrap();
    store
        .execute(
            "INSERT INTO plugin_sample_rows VALUES (1, ?)",
            vec![SqlValue::Text("ok".to_owned())],
        )
        .await
        .unwrap();
    let rows = store
        .query(
            "SELECT note FROM plugin_sample_rows WHERE id = 1",
            Vec::new(),
        )
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(
        rows[0].get("note").and_then(serde_json::Value::as_str),
        Some("ok")
    );
    assert!(lab.plugin_store("BAD!ID").is_err());
}
