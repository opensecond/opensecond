//! Persistent execution token lease TTL pruning tests.

use opensecond_core::agents::AgentId;
use opensecond_core::execution::{EndpointKind, ExecutionPolicy, RuntimeKind};
use opensecond_core::{RoomId, SpaceId};
use opensecond_db::{LEASE_RETENTION_MS, TokenLeaseRecord};

use crate::common::{at, database};

fn lease(
    seed: u8,
    room_id: RoomId,
    issued_at_ms: i64,
    expires_at_ms: Option<i64>,
) -> TokenLeaseRecord {
    TokenLeaseRecord {
        token_hash: [seed; 32],
        actor_agent_id: AgentId::MAIN,
        space_id: SpaceId::PERSONAL,
        scope_id: room_id,
        thread_id: None,
        run_id: None,
        session_id: None,
        runtime_kind: RuntimeKind::CodingRunner,
        policy: ExecutionPolicy::Coding,
        allowed_endpoint: EndpointKind::Runner,
        fence_token: 1,
        issued_at_ms,
        expires_at_ms,
        is_guest: false,
    }
}

#[tokio::test]
async fn prune_stale_removes_only_revoked_or_expired_older_than_cutoff_in_batches() {
    let (_dir, db) = database().await;
    let store = db.token_leases();
    let day_ms: i64 = 24 * 60 * 60 * 1000;
    let now_ms = at(100_000).as_millisecond() + 30 * day_ms;
    let cutoff_ms = now_ms - LEASE_RETENTION_MS;

    // 1. Active non-expiring
    store
        .insert(&lease(1, RoomId::MAIN, now_ms, None))
        .await
        .unwrap();
    // 2. Active future expiry
    store
        .insert(&lease(2, RoomId::MAIN, now_ms, Some(now_ms + day_ms)))
        .await
        .unwrap();
    // 3. Revoked 6 days ago (< 7d)
    store
        .insert(&lease(3, RoomId::MAIN, now_ms - 8 * day_ms, None))
        .await
        .unwrap();
    store
        .revoke_by_hash([3; 32], now_ms - 6 * day_ms)
        .await
        .unwrap();
    // 4. Expired 6 days ago (< 7d)
    store
        .insert(&lease(
            4,
            RoomId::MAIN,
            now_ms - 8 * day_ms,
            Some(now_ms - 6 * day_ms),
        ))
        .await
        .unwrap();
    // 5. Revoked 8 days ago (> 7d)
    store
        .insert(&lease(5, RoomId::MAIN, now_ms - 10 * day_ms, None))
        .await
        .unwrap();
    store
        .revoke_by_hash([5; 32], now_ms - 8 * day_ms)
        .await
        .unwrap();
    // 6. Expired 8 days ago (> 7d)
    store
        .insert(&lease(
            6,
            RoomId::MAIN,
            now_ms - 10 * day_ms,
            Some(now_ms - 8 * day_ms),
        ))
        .await
        .unwrap();

    // Limit 0 deletes nothing.
    assert_eq!(store.prune_stale(cutoff_ms, 0).await.unwrap(), 0);
    // Bounded batching deletes one stale row per call.
    assert_eq!(store.prune_stale(cutoff_ms, 1).await.unwrap(), 1);
    assert_eq!(store.prune_stale(cutoff_ms, 1).await.unwrap(), 1);
    // Idempotent once >7d rows are gone.
    assert_eq!(store.prune_stale(cutoff_ms, 10).await.unwrap(), 0);

    // Confirm remaining rows are exactly seeds 1, 2, 3, and 4.
    let url = opensecond_db::DatabaseUrl::from_path(db.path()).unwrap();
    let conn = sea_orm::Database::connect(url.as_str()).await.unwrap();
    let rows = sea_orm::ConnectionTrait::query_all_raw(
        &conn,
        sea_orm::Statement::from_string(
            sea_orm::DatabaseBackend::Sqlite,
            "SELECT token_hash FROM execution_token_leases ORDER BY token_hash ASC".to_owned(),
        ),
    )
    .await
    .unwrap();
    conn.close().await.unwrap();

    let kept: Vec<u8> = rows
        .into_iter()
        .map(|row| row.try_get::<Vec<u8>>("", "token_hash").unwrap()[0])
        .collect();
    assert_eq!(kept, vec![1, 2, 3, 4]);
}
