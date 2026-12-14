//! `prefix_ledger` store integration against SQLite: a session's frozen prefix and what it
//! has seen are written, read back after a reopen, updated in place and forgotten.

use opensecond_db::{PrefixLedgerRow, prefix_sha256};

use crate::common::{at, database, reopen};

fn row(session: &str, prefix: &str) -> PrefixLedgerRow {
    PrefixLedgerRow {
        session_id: session.to_owned(),
        engine: "claude".to_owned(),
        agent: "ember:abc".to_owned(),
        lane: "room:1".to_owned(),
        prefix_epoch: 1,
        prefix_sha256: String::new(),
        prefix_text: prefix.to_owned(),
        seen_profile: Some("p1".to_owned()),
        seen_rules: None,
        seen_channels: Some(r#"{"1":"Main"}"#.to_owned()),
        seen_cards: Some("{}".to_owned()),
        created_at: at(1),
        updated_at: at(1),
    }
}

#[tokio::test]
async fn a_session_s_prefix_and_what_it_saw_are_kept_and_forgotten() {
    let (dir, db) = database().await;
    let store = db.prefix_ledger();
    assert_eq!(store.get("s-1").await.unwrap(), None);

    store
        .put(&row("s-1", "You are the assistant."))
        .await
        .unwrap();
    let kept = store.get("s-1").await.unwrap().unwrap();
    assert_eq!(kept.prefix_text, "You are the assistant.");
    // The hash is the store's, from the text.
    assert_eq!(kept.prefix_sha256, prefix_sha256("You are the assistant."));
    assert_eq!(kept.prefix_sha256.len(), 64);
    assert_eq!(kept.seen_profile.as_deref(), Some("p1"));
    assert_eq!(kept.seen_rules, None);

    // Another pool on the same file reads the same row.
    let other = reopen(&dir).await.prefix_ledger();
    assert_eq!(other.get("s-1").await.unwrap(), Some(kept.clone()));

    // Written again: what it saw changes, the time it was made stays.
    let mut seen = row("s-1", "You are the assistant.");
    seen.seen_rules = Some("r1".to_owned());
    seen.created_at = at(9);
    seen.updated_at = at(5);
    store.put(&seen).await.unwrap();
    let updated = store.get("s-1").await.unwrap().unwrap();
    assert_eq!(updated.seen_rules.as_deref(), Some("r1"));
    assert_eq!(updated.created_at, at(1));
    assert_eq!(updated.updated_at, at(5));

    // Another session's row is its own.
    store.put(&row("s-2", "Other.")).await.unwrap();
    assert!(store.remove("s-1").await.unwrap());
    assert!(!store.remove("s-1").await.unwrap());
    assert_eq!(store.get("s-1").await.unwrap(), None);
    assert!(store.get("s-2").await.unwrap().is_some());
}

#[test]
fn the_prefix_hash_is_sha256_hex() {
    assert_eq!(
        prefix_sha256(""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
}
