import { mediaKeyHash, serverIdHash, type MirrorDb } from "@/mirror";
import type { ServerImageDiskCache } from "./serverImageLoader";

/** Default per-server LRU media cache budget on Mobile: 150 MB. */
export const DEFAULT_MEDIA_BUDGET_BYTES = 150 * 1024 * 1024;

/** Platform-agnostic file system contract for `<cache>/media/<server_id_hash>/`. */
export interface MediaFileSystem {
  mediaDirFor(serverHash: string): string;
  exists(localPath: string): Promise<boolean>;
  writeFile(dir: string, filename: string, bytes: Uint8Array): Promise<string>;
  deleteFile(localPath: string): Promise<void>;
  deleteDir(dir: string): Promise<void>;
}

function extensionForMime(contentType: string | null | undefined): string {
  const clean = contentType?.split(";")[0]?.trim().toLowerCase() ?? "";
  if (clean === "image/webp") return ".webp";
  if (clean === "image/png") return ".png";
  if (clean === "image/gif") return ".gif";
  if (clean === "image/heic" || clean === "image/heif") return ".heic";
  if (clean === "image/jpeg" || clean === "image/jpg") return ".jpg";
  return ".img";
}

function mimeForPath(mediaKey: string, contentType: string | null | undefined): string {
  const clean = contentType?.split(";")[0]?.trim();
  if (clean && clean.startsWith("image/")) return clean;
  const base = mediaKey.split("?")[0]?.toLowerCase() ?? "";
  if (base.endsWith(".webp")) return "image/webp";
  if (base.endsWith(".png")) return "image/png";
  if (base.endsWith(".gif")) return "image/gif";
  if (base.endsWith(".heic") || base.endsWith(".heif")) return "image/heic";
  return "image/jpeg";
}

export interface MediaCacheOptions {
  mirror: MirrorDb;
  fs: MediaFileSystem;
  budgetBytes?: number;
  now?: () => number;
}

/**
 * Per-server media cache indexed in SQLite `media_cache` with deterministic LRU eviction
 * ordered by `last_accessed_at ASC` and stored under `<cache>/media/<server_id_hash>/`.
 */
export function createMediaCache(options: MediaCacheOptions) {
  const { mirror, fs, budgetBytes = DEFAULT_MEDIA_BUDGET_BYTES, now = () => Date.now() } = options;

  async function get(serverId: string, mediaKey: string): Promise<string | null> {
    const entry = mirror.getMediaEntry(serverId, mediaKey);
    if (!entry) return null;
    const present = await fs.exists(entry.localPath).catch(() => false);
    if (!present) {
      mirror.deleteMediaEntry(serverId, mediaKey);
      return null;
    }
    mirror.touchMediaEntry(serverId, mediaKey, new Date(now()).toISOString());
    return entry.localPath;
  }

  async function put(
    serverId: string,
    mediaKey: string,
    bytes: Uint8Array,
    metadata?: { contentType?: string | null; etag?: string | null; width?: number | null; height?: number | null },
  ): Promise<string> {
    const sHash = serverIdHash(serverId);
    const dir = fs.mediaDirFor(sHash);
    const mimeType = mimeForPath(mediaKey, metadata?.contentType);
    const filename = `${mediaKeyHash(mediaKey)}${extensionForMime(mimeType)}`;
    const localPath = await fs.writeFile(dir, filename, bytes);
    const ts = new Date(now()).toISOString();

    mirror.upsertMediaEntry(serverId, {
      mediaKey,
      localPath,
      mimeType,
      width: metadata?.width ?? null,
      height: metadata?.height ?? null,
      byteSize: bytes.byteLength,
      etag: metadata?.etag ?? null,
      lastAccessedAt: ts,
      createdAt: ts,
    });

    const evicted = mirror.evictMediaLru(serverId, budgetBytes, mediaKey);
    for (const old of evicted) {
      await fs.deleteFile(old.localPath).catch(() => undefined);
    }

    return localPath;
  }

  async function wipeServer(serverId: string): Promise<void> {
    const sHash = serverIdHash(serverId);
    await fs.deleteDir(fs.mediaDirFor(sHash)).catch(() => undefined);
  }

  function asDiskCache(getServerId: () => string | null): ServerImageDiskCache {
    return {
      get: async (key) => {
        const sid = getServerId();
        if (!sid) return null;
        return get(sid, key);
      },
      put: async (key, bytes, contentType, metadata) => {
        const sid = getServerId();
        if (!sid) {
          throw new Error("No active server_id for media cache write");
        }
        return put(sid, key, bytes, {
          contentType,
          etag: metadata?.etag ?? null,
          width: metadata?.width ?? null,
          height: metadata?.height ?? null,
        });
      },
    };
  }

  return {
    get,
    put,
    wipeServer,
    asDiskCache,
    budgetBytes,
  };
}

export type MediaCache = ReturnType<typeof createMediaCache>;
