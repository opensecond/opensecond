import { asString, parseJsonSafe, type MirrorEntityCacheRecord } from "../mappers";
import { assertServerId, safeMirrorJson } from "../serverId";
import type { SqliteAsyncTransaction, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface EntityCacheInput {
  kind: string;
  entityKey: string;
  roomId?: number | null;
  payload: unknown;
  etag?: string | null;
  syncSeq?: number;
  expiresAt?: string | null;
}

const UPSERT_ENTITY_SQL = `INSERT INTO entities_cache (server_id, kind, entity_key, room_id, payload_json, etag, sync_seq, updated_at, expires_at)
VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(server_id, kind, entity_key) DO UPDATE SET
  room_id = excluded.room_id,
  payload_json = excluded.payload_json,
  etag = COALESCE(excluded.etag, entities_cache.etag),
  sync_seq = excluded.sync_seq,
  updated_at = excluded.updated_at,
  expires_at = excluded.expires_at`;

export function rowToEntity<T>(row: SqlRow): MirrorEntityCacheRecord<T> {
  return {
    serverId: String(row.server_id),
    kind: String(row.kind),
    entityKey: String(row.entity_key),
    roomId: row.room_id == null ? null : Number(row.room_id),
    payload: parseJsonSafe<T>(row.payload_json as string, null as T),
    etag: (row.etag as string | null) ?? null,
    syncSeq: Number(row.sync_seq ?? 0),
    updatedAt: asString(row.updated_at),
    expiresAt: (row.expires_at as string | null) ?? null,
  };
}

export function createEntitiesStore(ctx: MirrorStoreContext) {
  function getEntity<T = unknown>(serverId: string, kind: string, entityKey: string): MirrorEntityCacheRecord<T> | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [
      sid,
      kind,
      entityKey,
    ]);
    return row ? rowToEntity<T>(row) : null;
  }

  function listEntitiesByKind<T = unknown>(serverId: string, kind?: string, roomId?: number): MirrorEntityCacheRecord<T>[] {
    const sid = assertServerId(serverId);
    if (kind !== undefined && roomId !== undefined) {
      return ctx.adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? AND room_id = ? ORDER BY updated_at DESC", [
          sid,
          kind,
          roomId,
        ])
        .map((r) => rowToEntity<T>(r));
    }
    if (kind !== undefined) {
      return ctx.adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND kind = ? ORDER BY updated_at DESC", [sid, kind])
        .map((r) => rowToEntity<T>(r));
    }
    if (roomId !== undefined) {
      return ctx.adapter
        .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? AND room_id = ? ORDER BY updated_at DESC", [sid, roomId])
        .map((r) => rowToEntity<T>(r));
    }
    return ctx.adapter
      .getAllSync("SELECT * FROM entities_cache WHERE server_id = ? ORDER BY updated_at DESC", [sid])
      .map((r) => rowToEntity<T>(r));
  }

  function upsertEntity(serverId: string, entry: EntityCacheInput): void {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    ctx.adapter.runSync(UPSERT_ENTITY_SQL, [
      sid,
      entry.kind,
      entry.entityKey,
      entry.roomId ?? null,
      safeMirrorJson(entry.payload),
      entry.etag ?? null,
      entry.syncSeq ?? 0,
      ts,
      entry.expiresAt ?? null,
    ]);
  }

  async function upsertEntityAsync(tx: SqliteAsyncTransaction, serverId: string, entry: EntityCacheInput): Promise<void> {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    await tx.runAsync(UPSERT_ENTITY_SQL, [
      sid,
      entry.kind,
      entry.entityKey,
      entry.roomId ?? null,
      safeMirrorJson(entry.payload),
      entry.etag ?? null,
      entry.syncSeq ?? 0,
      ts,
      entry.expiresAt ?? null,
    ]);
  }

  function deleteEntity(serverId: string, kind: string, entityKey: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM entities_cache WHERE server_id = ? AND kind = ? AND entity_key = ?", [sid, kind, entityKey]);
  }

  return {
    getEntity,
    listEntitiesByKind,
    upsertEntity,
    upsertEntityAsync,
    deleteEntity,
  };
}
