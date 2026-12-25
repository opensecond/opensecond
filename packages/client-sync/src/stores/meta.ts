import { asString, type MirrorSyncMeta } from "../mappers";
import { MIRROR_SCHEMA_VERSION } from "../schema";
import { assertServerId } from "../serverId";
import type { SqliteAsyncTransaction, SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export interface SyncMetaPatch {
  lastSeq?: number;
  bootstrapAt?: string | null;
  schemaVersion?: number;
  serverSchemaEpoch?: string | null;
  etag?: string | null;
  updatedAt?: string;
}

const UPSERT_SYNC_META_SQL = `INSERT INTO sync_meta (server_id, last_seq, bootstrap_at, schema_version, server_schema_epoch, etag, updated_at)
VALUES (?, ?, ?, ?, ?, ?, ?)
ON CONFLICT(server_id) DO UPDATE SET
  last_seq = excluded.last_seq,
  bootstrap_at = excluded.bootstrap_at,
  schema_version = excluded.schema_version,
  server_schema_epoch = excluded.server_schema_epoch,
  etag = excluded.etag,
  updated_at = excluded.updated_at`;

export function rowToSyncMeta(row: SqlRow): MirrorSyncMeta {
  return {
    serverId: String(row.server_id),
    lastSeq: Number(row.last_seq ?? 0),
    bootstrapAt: (row.bootstrap_at as string | null) ?? null,
    schemaVersion: Number(row.schema_version ?? MIRROR_SCHEMA_VERSION),
    serverSchemaEpoch: (row.server_schema_epoch as string | null) ?? null,
    etag: (row.etag as string | null) ?? null,
    updatedAt: asString(row.updated_at),
  };
}

function mergeSyncMeta(sid: string, current: MirrorSyncMeta | null, patch: SyncMetaPatch, ctx: MirrorStoreContext): MirrorSyncMeta {
  return {
    serverId: sid,
    lastSeq: patch.lastSeq ?? current?.lastSeq ?? 0,
    bootstrapAt: patch.bootstrapAt !== undefined ? patch.bootstrapAt : (current?.bootstrapAt ?? null),
    schemaVersion: patch.schemaVersion ?? current?.schemaVersion ?? ctx.targetVersion,
    serverSchemaEpoch: patch.serverSchemaEpoch !== undefined ? patch.serverSchemaEpoch : (current?.serverSchemaEpoch ?? null),
    etag: patch.etag !== undefined ? patch.etag : (current?.etag ?? null),
    updatedAt: patch.updatedAt ?? ctx.now(),
  };
}

export function createMetaStore(ctx: MirrorStoreContext) {
  function getSyncMeta(serverId: string): MirrorSyncMeta | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM sync_meta WHERE server_id = ?", [sid]);
    return row ? rowToSyncMeta(row) : null;
  }

  function upsertSyncMeta(serverId: string, patch: SyncMetaPatch): MirrorSyncMeta {
    const sid = assertServerId(serverId);
    const next = mergeSyncMeta(sid, getSyncMeta(sid), patch, ctx);
    ctx.adapter.runSync(UPSERT_SYNC_META_SQL, [
      next.serverId,
      next.lastSeq,
      next.bootstrapAt,
      next.schemaVersion,
      next.serverSchemaEpoch,
      next.etag,
      next.updatedAt,
    ]);
    return next;
  }

  async function upsertSyncMetaAsync(tx: SqliteAsyncTransaction, serverId: string, patch: SyncMetaPatch): Promise<MirrorSyncMeta> {
    const sid = assertServerId(serverId);
    const row = await tx.getFirstAsync("SELECT * FROM sync_meta WHERE server_id = ?", [sid]);
    const current = row ? rowToSyncMeta(row) : null;
    const next = mergeSyncMeta(sid, current, patch, ctx);
    await tx.runAsync(UPSERT_SYNC_META_SQL, [
      next.serverId,
      next.lastSeq,
      next.bootstrapAt,
      next.schemaVersion,
      next.serverSchemaEpoch,
      next.etag,
      next.updatedAt,
    ]);
    return next;
  }

  return {
    getSyncMeta,
    upsertSyncMeta,
    upsertSyncMetaAsync,
  };
}
