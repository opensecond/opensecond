import { asString, type MirrorMediaRecord } from "../mappers";
import { assertServerId } from "../serverId";
import type { SqlRow } from "../sqlite";
import type { MirrorStoreContext } from "./context";

export function rowToMedia(row: SqlRow): MirrorMediaRecord {
  return {
    serverId: String(row.server_id),
    mediaKey: String(row.media_key),
    localPath: String(row.local_path),
    mimeType: String(row.mime_type),
    width: row.width == null ? null : Number(row.width),
    height: row.height == null ? null : Number(row.height),
    byteSize: Number(row.byte_size ?? 0),
    etag: (row.etag as string | null) ?? null,
    lastAccessedAt: asString(row.last_accessed_at),
    createdAt: asString(row.created_at),
  };
}

export function createMediaStore(ctx: MirrorStoreContext) {
  function getMediaEntry(serverId: string, mediaKey: string): MirrorMediaRecord | null {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync("SELECT * FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, mediaKey]);
    return row ? rowToMedia(row) : null;
  }

  function touchMediaEntry(serverId: string, mediaKey: string, nowIso: string = ctx.now()): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("UPDATE media_cache SET last_accessed_at = ? WHERE server_id = ? AND media_key = ?", [nowIso, sid, mediaKey]);
  }

  function upsertMediaEntry(
    serverId: string,
    entry: {
      mediaKey: string;
      localPath: string;
      mimeType: string;
      width?: number | null;
      height?: number | null;
      byteSize: number;
      etag?: string | null;
      lastAccessedAt?: string;
      createdAt?: string;
    },
  ): MirrorMediaRecord {
    const sid = assertServerId(serverId);
    const ts = ctx.now();
    const lastAccessedAt = entry.lastAccessedAt ?? ts;
    const createdAt = entry.createdAt ?? ts;
    ctx.adapter.runSync(
      `INSERT INTO media_cache (server_id, media_key, local_path, mime_type, width, height, byte_size, etag, last_accessed_at, created_at)
       VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
       ON CONFLICT(server_id, media_key) DO UPDATE SET
         local_path = excluded.local_path,
         mime_type = excluded.mime_type,
         width = excluded.width,
         height = excluded.height,
         byte_size = excluded.byte_size,
         etag = excluded.etag,
         last_accessed_at = excluded.last_accessed_at`,
      [
        sid,
        entry.mediaKey,
        entry.localPath,
        entry.mimeType,
        entry.width ?? null,
        entry.height ?? null,
        entry.byteSize,
        entry.etag ?? null,
        lastAccessedAt,
        createdAt,
      ],
    );
    return getMediaEntry(sid, entry.mediaKey)!;
  }

  function deleteMediaEntry(serverId: string, mediaKey: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, mediaKey]);
  }

  function clearMediaEntries(serverId: string): void {
    const sid = assertServerId(serverId);
    ctx.adapter.runSync("DELETE FROM media_cache WHERE server_id = ?", [sid]);
  }

  function getMediaTotalBytes(serverId: string): number {
    const sid = assertServerId(serverId);
    const row = ctx.adapter.getFirstSync<{ total: number | null }>(
      "SELECT COALESCE(SUM(byte_size), 0) AS total FROM media_cache WHERE server_id = ?",
      [sid],
    );
    return Number(row?.total ?? 0);
  }

  function listMediaEntries(serverId: string): MirrorMediaRecord[] {
    const sid = assertServerId(serverId);
    return ctx.adapter
      .getAllSync("SELECT * FROM media_cache WHERE server_id = ? ORDER BY last_accessed_at ASC, created_at ASC, media_key ASC", [sid])
      .map(rowToMedia);
  }

  function evictMediaLru(serverId: string, budgetBytes: number, keepMediaKey?: string): MirrorMediaRecord[] {
    const sid = assertServerId(serverId);
    const evicted: MirrorMediaRecord[] = [];
    ctx.adapter.withTransactionSync(() => {
      let total = getMediaTotalBytes(sid);
      if (total <= budgetBytes) return;
      const candidates = ctx.adapter
        .getAllSync("SELECT * FROM media_cache WHERE server_id = ? ORDER BY last_accessed_at ASC, created_at ASC, media_key ASC", [sid])
        .map(rowToMedia);
      for (const candidate of candidates) {
        if (total <= budgetBytes) break;
        if (keepMediaKey && candidate.mediaKey === keepMediaKey) continue;
        ctx.adapter.runSync("DELETE FROM media_cache WHERE server_id = ? AND media_key = ?", [sid, candidate.mediaKey]);
        total -= candidate.byteSize;
        evicted.push(candidate);
      }
    });
    return evicted;
  }

  return {
    getMediaEntry,
    touchMediaEntry,
    upsertMediaEntry,
    deleteMediaEntry,
    clearMediaEntries,
    getMediaTotalBytes,
    listMediaEntries,
    evictMediaLru,
  };
}
