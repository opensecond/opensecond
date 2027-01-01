//! Core wake counts (`messages` + `log_lines`) and `Database::plugin_store` namespace isolation.

use opensecond_core::RoomId;
use opensecond_core::message::{Author, NewMessage};
use opensecond_db::SqlValue;

use crate::common::{at, database};

#[tokio::test]
async fn wake_counts_and_plugin_store_isolation() {
    let (_dir, db) = database().await;

    let counts = db.wake_counts_since(at(0), "Checked").await.unwrap();
    assert_eq!((counts.event_turns, counts.quiet_turns), (0, 0));

    db.messages()
        .append(
            NewMessage {
                room: RoomId::MAIN,
                author: Author::Event,
                text: "Wake event".to_owned(),
                reply_to: None,
            },
            at(8),
        )
        .await
        .unwrap();
    db.log().add("Checked", at(10)).await.unwrap();

    let counts = db.wake_counts_since(at(5), "Checked").await.unwrap();
    assert_eq!((counts.event_turns, counts.quiet_turns), (1, 1));
    let log_counts = db.log().wake_counts_since(at(9), "Checked").await.unwrap();
    assert_eq!((log_counts.event_turns, log_counts.quiet_turns), (0, 1));
    let later = db.wake_counts_since(at(11), "Checked").await.unwrap();
    assert_eq!((later.event_turns, later.quiet_turns), (0, 0));

    let store = db.plugin_store("sample").unwrap();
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
    assert!(db.plugin_store("BAD!ID").is_err());
}
