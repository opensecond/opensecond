//! What the server keeps of its connections (ADR 0046): Space bindings, per-group policies,
//! lifecycles and the append-only action ledger, against SQLite.

use opensecond_core::SpaceId;
use opensecond_db::{LedgerCounts, LedgerEntry, StoredConnectionState, StoredPolicy};

use crate::common::{at, database, reopen};

fn entry(minutes: i64, connection: &str, decision: &str) -> LedgerEntry {
    LedgerEntry {
        at: at(minutes),
        connection_id: connection.to_owned(),
        kind: "device".to_owned(),
        action_group: "change".to_owned(),
        tool: "browser_click".to_owned(),
        space_id: "1".to_owned(),
        agent_id: "main".to_owned(),
        decision: decision.to_owned(),
        ..LedgerEntry::default()
    }
}

#[tokio::test]
async fn bindings_are_replaced_whole() {
    let (_dir, db) = database().await;
    let store = db.connections();
    assert_eq!(store.bindings().await.unwrap(), Vec::new());
    store
        .set_bindings("connection:slack:acme", &[SpaceId::PERSONAL], at(1))
        .await
        .unwrap();
    store
        .set_bindings(
            "chrome_profile:3",
            &[SpaceId::PERSONAL, SpaceId::PERSONAL],
            at(1),
        )
        .await
        .unwrap();
    store
        .set_bindings("connection:slack:acme", &[], at(2))
        .await
        .unwrap();
    assert_eq!(
        store.bindings().await.unwrap(),
        vec![("chrome_profile:3".to_owned(), SpaceId::PERSONAL)]
    );
}

#[tokio::test]
async fn policies_and_lifecycles_survive_a_restart_and_are_forgotten_together() {
    let (dir, db) = database().await;
    let store = db.connections();
    let policy = StoredPolicy {
        connection_id: "github:work".to_owned(),
        action_group: "change".to_owned(),
        policy: "never".to_owned(),
        rule: "{}".to_owned(),
        updated_at: at(1),
    };
    store.set_policy(&policy).await.unwrap();
    store
        .set_policy(&StoredPolicy {
            policy: "ask".to_owned(),
            updated_at: at(2),
            ..policy.clone()
        })
        .await
        .unwrap();
    let state = StoredConnectionState {
        connection_id: "github:work".to_owned(),
        label: Some("Work".to_owned()),
        paused_at: Some(at(3)),
        paused_by: Some("owner".to_owned()),
        snoozed_until: None,
        scope: Some("[\"repo:acme/site\"]".to_owned()),
    };
    store.put_state(&state, at(3)).await.unwrap();
    store
        .set_bindings("connection:github:work", &[SpaceId::PERSONAL], at(3))
        .await
        .unwrap();

    drop(db);
    let db = reopen(&dir).await;
    let store = db.connections();
    let kept = store.policies().await.unwrap();
    assert_eq!(kept.len(), 1, "one rule per connection and group");
    assert_eq!(kept[0].policy, "ask");
    assert_eq!(store.state("github:work").await.unwrap(), Some(state));
    assert_eq!(store.states().await.unwrap().len(), 1);

    store
        .forget("github:work", "connection:github:work")
        .await
        .unwrap();
    assert_eq!(store.policies().await.unwrap(), Vec::new());
    assert_eq!(store.state("github:work").await.unwrap(), None);
    assert_eq!(store.bindings().await.unwrap(), Vec::new());
}

#[tokio::test]
async fn the_ledger_is_append_only_and_counts_the_last_week() {
    let (_dir, db) = database().await;
    let store = db.connections();
    let first = store
        .append(&entry(0, "chrome:1", "allowed"))
        .await
        .unwrap();
    store.append(&entry(10, "chrome:1", "never")).await.unwrap();
    store
        .append(&entry(20, "chrome:1", "approved"))
        .await
        .unwrap();
    store
        .append(&entry(30, "hands", "space_denied"))
        .await
        .unwrap();
    store
        .append(&LedgerEntry {
            as_owner: true,
            kind: "app".to_owned(),
            action_group: "send".to_owned(),
            ..entry(40, "slack:acme", "allowed")
        })
        .await
        .unwrap();
    store
        .append(&LedgerEntry {
            as_owner: true,
            standing_ok: true,
            kind: "app".to_owned(),
            action_group: "send".to_owned(),
            ..entry(50, "slack:acme", "allowed")
        })
        .await
        .unwrap();
    // An asked send is not one sent without an OK.
    store
        .append(&LedgerEntry {
            as_owner: true,
            kind: "app".to_owned(),
            ..entry(60, "slack:acme", "asked")
        })
        .await
        .unwrap();
    // A decision the table doesn't know is refused.
    assert!(store.append(&entry(70, "x", "maybe")).await.is_err());

    assert_eq!(
        store.counts_since(at(5)).await.unwrap(),
        LedgerCounts {
            actions: 3,
            sent_without_ok: 1,
            sent_under_standing_ok: 1,
        }
    );
    assert_eq!(store.counts_since(at(0)).await.unwrap().actions, 4);
    let by = store.actions_by_connection(at(0)).await.unwrap();
    assert_eq!(by.get("chrome:1"), Some(&2));
    assert_eq!(by.get("slack:acme"), Some(&2));
    assert_eq!(by.get("hands"), None, "a refusal is no action");

    let rows = store.ledger("chrome:1", None, 10).await.unwrap();
    assert_eq!(
        rows.iter()
            .map(|r| r.entry.decision.as_str())
            .collect::<Vec<_>>(),
        ["approved", "never", "allowed"],
        "newest first"
    );
    let older = store
        .ledger("chrome:1", Some(rows[1].id), 10)
        .await
        .unwrap();
    assert_eq!(older.len(), 1);
    assert_eq!(older[0].id, first);
}
