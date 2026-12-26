import { mediaKeyHash, serverIdHash, type MirrorDb } from "@/mirror";
import type { ServerImageDiskCache } from "./serverImageLoader";

/** Default per-server persistent LRU media cache budget on Mobile: 512 MB. */
export const DEFAULT_MEDIA_BUDGET_BYTES = 512 * 1024 * 1024;
/** Minimum elapsed time before `getSync` writes an updated `last_accessed_at` timestamp to SQLite. */
export const DEFAULT_LRU_TOUCH_THROTTLE_MS = 60_000;

/** Platform-agnostic file system contract for `<document>/media/<server_id_hash>/`. */
export interface MediaFileSystem {
  mediaDirFor(serverHash: string): string;
  resolveUri?(storedPath: string): string;
  existsSync?(localPath: string): boolean;
  exists(localPath: string): Promise<boolean>;
  writeFile(dir: string, filename: string, bytes: Uint8Array): Promise<string>;
  copyFromUri?(srcUri: string, dir: string, filename: string): Promise<{ uri: string; byteSize: number }>;
  readBytes?(localPath: string): Promise<Uint8Array>;
  readText?(localPath: string): Promise<string>;
  deleteFile(localPath: string): Promise<void>;
  deleteDir(dir: string): Promise<void>;
}

const MIME_TO_EXT: Record<string, string> = {
  "image/webp": ".webp",
  "image/png": ".png",
  "image/gif": ".gif",
  "image/heic": ".heic",
  "image/heif": ".heic",
  "image/jpeg": ".jpg",
  "image/jpg": ".jpg",
  "image/bmp": ".bmp",
  "image/svg+xml": ".svg",
  "video/mp4": ".mp4",
  "video/quicktime": ".mov",
  "video/webm": ".webm",
  "video/x-m4v": ".m4v",
  "video/x-matroska": ".mkv",
  "video/3gpp": ".3gp",
  "audio/mpeg": ".mp3",
  "audio/mp3": ".mp3",
  "audio/mp4": ".m4a",
  "audio/x-m4a": ".m4a",
  "audio/m4a": ".m4a",
  "audio/ogg": ".ogg",
  "audio/wav": ".wav",
  "audio/x-wav": ".wav",
  "audio/wave": ".wav",
  "text/html": ".html",
  "application/xhtml+xml": ".html",
  "text/plain": ".txt",
  "text/markdown": ".md",
  "text/x-markdown": ".md",
  "application/json": ".json",
  "text/json": ".json",
  "text/csv": ".csv",
  "application/pdf": ".pdf",
};

const EXT_TO_MIME: Record<string, string> = {
  ".webp": "image/webp",
  ".png": "image/png",
  ".gif": "image/gif",
  ".heic": "image/heic",
  ".heif": "image/heic",
  ".jpg": "image/jpeg",
  ".jpeg": "image/jpeg",
  ".bmp": "image/bmp",
  ".svg": "image/svg+xml",
  ".mp4": "video/mp4",
  ".mov": "video/quicktime",
  ".webm": "video/webm",
  ".m4v": "video/x-m4v",
  ".mkv": "video/x-matroska",
  ".3gp": "video/3gpp",
  ".mp3": "audio/mpeg",
  ".m4a": "audio/mp4",
  ".ogg": "audio/ogg",
  ".wav": "audio/wav",
  ".html": "text/html",
  ".htm": "text/html",
  ".txt": "text/plain",
  ".log": "text/plain",
  ".md": "text/markdown",
  ".markdown": "text/markdown",
  ".json": "application/json",
  ".csv": "text/csv",
  ".pdf": "application/pdf",
};

const RELATIVE_MEDIA_PATH_RE = /^media\/([^/]+)\/(.+)$/;
const CLEAN_EXT_RE = /^\.[a-z0-9]{1,8}$/;

function extractPathExtension(mediaKey: string | null | undefined): string {
  if (!mediaKey) return "";
  const withoutHash = mediaKey.split("#")[0] ?? "";
  const pathOnly = withoutHash.split("?")[0] ?? "";
  const base = pathOnly.split("/").pop() ?? "";
  const dot = base.lastIndexOf(".");
  if (dot <= 0) return "";
  const ext = base.slice(dot).toLowerCase();
  return CLEAN_EXT_RE.test(ext) ? ext : "";
}

export function extensionForMime(contentType: string | null | undefined, mediaKey?: string | null): string {
  const clean = contentType?.split(";")[0]?.trim().toLowerCase() ?? "";
  const mapped = MIME_TO_EXT[clean];
  if (mapped) return mapped;
  const fromPath = extractPathExtension(mediaKey);
  if (fromPath) return fromPath;
  return ".bin";
}

export function mimeForPath(mediaKey: string, contentType: string | null | undefined): string {
  const clean = contentType?.split(";")[0]?.trim().toLowerCase() ?? "";
  if (clean && clean !== "application/octet-stream") return clean;
  const ext = extractPathExtension(mediaKey);
  const mapped = EXT_TO_MIME[ext];
  if (mapped) return mapped;
  const withoutHash = mediaKey.split("#")[0] ?? "";
  const qIdx = withoutHash.indexOf("?");
  if (qIdx >= 0) {
    const query = withoutHash.slice(qIdx + 1).toLowerCase();
    const params = query.split("&");
    if (params.includes("fmt=webp")) return "image/webp";
    if (params.includes("fmt=jpeg") || params.includes("fmt=jpg")) return "image/jpeg";
  }
  return "application/octet-stream";
}

export interface MediaMetadata {
  contentType?: string | null;
  etag?: string | null;
  width?: number | null;
  height?: number | null;
}

export interface MediaCacheStats {
  entryCount: number;
  totalBytes: number;
  budgetBytes: number;
}

export interface MediaCacheOptions {
  mirror: MirrorDb;
  fs: MediaFileSystem;
  budgetBytes?: number;
  touchThrottleMs?: number;
  now?: () => number;
}

/**
 * Per-server persistent media cache indexed in SQLite `media_cache` using relative paths
 * (`media/<server_id_hash>/<filename>`) so entries survive iOS container UUID rotation,
 * with deterministic LRU eviction ordered by `last_accessed_at ASC`.
 */
export function createMediaCache(options: MediaCacheOptions) {
  const {
    mirror,
    fs,
    budgetBytes = DEFAULT_MEDIA_BUDGET_BYTES,
    touchThrottleMs = DEFAULT_LRU_TOUCH_THROTTLE_MS,
    now = () => Date.now(),
  } = options;

  function resolveLocalUri(storedPath: string): string {
    if (fs.resolveUri) {
      return fs.resolveUri(storedPath);
    }
    const rel = RELATIVE_MEDIA_PATH_RE.exec(storedPath);
    if (rel?.[1] && rel[2]) {
      return `${fs.mediaDirFor(rel[1]).replace(/\/+$/, "")}/${rel[2]}`;
    }
    return storedPath;
  }

  function getSync(serverId: string, mediaKey: string): string | null {
    if (!fs.existsSync) return null;
    const entry = mirror.getMediaEntry(serverId, mediaKey);
    if (!entry) return null;
    const resolved = resolveLocalUri(entry.localPath);
    if (!fs.existsSync(resolved)) {
      mirror.deleteMediaEntry(serverId, mediaKey);
      return null;
    }
    const nowMs = now();
    const lastMs = Date.parse(entry.lastAccessedAt);
    if (!Number.isFinite(lastMs) || nowMs - lastMs > touchThrottleMs) {
      mirror.touchMediaEntry(serverId, mediaKey, new Date(nowMs).toISOString());
    }
    return resolved;
  }

  async function get(serverId: string, mediaKey: string): Promise<string | null> {
    const entry = mirror.getMediaEntry(serverId, mediaKey);
    if (!entry) return null;
    const resolved = resolveLocalUri(entry.localPath);
    const present = await fs.exists(resolved).catch(() => false);
    if (!present) {
      mirror.deleteMediaEntry(serverId, mediaKey);
      return null;
    }
    mirror.touchMediaEntry(serverId, mediaKey, new Date(now()).toISOString());
    return resolved;
  }

  async function recordAndEvict(
    serverId: string,
    mediaKey: string,
    relPath: string,
    mimeType: string,
    byteSize: number,
    metadata?: MediaMetadata,
  ): Promise<void> {
    const ts = new Date(now()).toISOString();
    mirror.upsertMediaEntry(serverId, {
      mediaKey,
      localPath: relPath,
      mimeType,
      width: metadata?.width ?? null,
      height: metadata?.height ?? null,
      byteSize,
      etag: metadata?.etag ?? null,
      lastAccessedAt: ts,
      createdAt: ts,
    });

    const evicted = mirror.evictMediaLru(serverId, budgetBytes, mediaKey);
    for (const old of evicted) {
      await fs.deleteFile(resolveLocalUri(old.localPath)).catch(() => undefined);
    }
  }

  async function put(serverId: string, mediaKey: string, bytes: Uint8Array, metadata?: MediaMetadata): Promise<string> {
    const sHash = serverIdHash(serverId);
    const dir = fs.mediaDirFor(sHash);
    const mimeType = mimeForPath(mediaKey, metadata?.contentType);
    const filename = `${mediaKeyHash(mediaKey)}${extensionForMime(mimeType, mediaKey)}`;
    const writtenUri = await fs.writeFile(dir, filename, bytes);
    const relPath = `media/${sHash}/${filename}`;
    await recordAndEvict(serverId, mediaKey, relPath, mimeType, bytes.byteLength, metadata);
    return writtenUri;
  }

  async function putFromLocalFile(serverId: string, mediaKey: string, srcUri: string, metadata?: MediaMetadata): Promise<string> {
    let mimeType = mimeForPath(mediaKey, metadata?.contentType);
    if (mimeType === "application/octet-stream" && !metadata?.contentType) {
      mimeType = mimeForPath(srcUri, null);
    }
    if (fs.copyFromUri) {
      const sHash = serverIdHash(serverId);
      const dir = fs.mediaDirFor(sHash);
      const filename = `${mediaKeyHash(mediaKey)}${extensionForMime(mimeType, mediaKey)}`;
      const { uri, byteSize } = await fs.copyFromUri(srcUri, dir, filename);
      const relPath = `media/${sHash}/${filename}`;
      await recordAndEvict(serverId, mediaKey, relPath, mimeType, byteSize, metadata);
      return uri;
    }
    if (fs.readBytes) {
      const bytes = await fs.readBytes(srcUri);
      return put(serverId, mediaKey, bytes, { ...metadata, contentType: mimeType });
    }
    throw new Error("MediaFileSystem does not support copying local files");
  }

  async function invalidate(serverId: string, mediaKey: string): Promise<void> {
    const entry = mirror.getMediaEntry(serverId, mediaKey);
    mirror.deleteMediaEntry(serverId, mediaKey);
    if (entry) {
      await fs.deleteFile(resolveLocalUri(entry.localPath)).catch(() => undefined);
    }
  }

  async function readText(serverId: string, mediaKey: string): Promise<string | null> {
    if (!fs.readText) return null;
    const uri = await get(serverId, mediaKey);
    if (!uri) return null;
    try {
      return await fs.readText(uri);
    } catch {
      return null;
    }
  }

  async function readBytes(serverId: string, mediaKey: string): Promise<Uint8Array | null> {
    if (!fs.readBytes) return null;
    const uri = await get(serverId, mediaKey);
    if (!uri) return null;
    try {
      return await fs.readBytes(uri);
    } catch {
      return null;
    }
  }

  function getStats(serverId: string): MediaCacheStats {
    const entries = mirror.listMediaEntries(serverId);
    const totalBytes = entries.reduce((sum, entry) => sum + entry.byteSize, 0);
    return { entryCount: entries.length, totalBytes, budgetBytes };
  }

  async function wipeServer(serverId: string): Promise<void> {
    const sHash = serverIdHash(serverId);
    await fs.deleteDir(fs.mediaDirFor(sHash)).catch(() => undefined);
  }

  async function clearServer(serverId: string): Promise<void> {
    mirror.clearMediaEntries(serverId);
    await wipeServer(serverId);
  }

  function asDiskCache(getServerId: () => string | null): ServerImageDiskCache {
    return {
      getSync: (key) => {
        const sid = getServerId();
        if (!sid) return null;
        return getSync(sid, key);
      },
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
      invalidate: async (key) => {
        const sid = getServerId();
        if (!sid) return;
        await invalidate(sid, key);
      },
    };
  }

  return {
    get,
    getSync,
    put,
    putFromLocalFile,
    invalidate,
    readText,
    readBytes,
    getStats,
    clearServer,
    wipeServer,
    asDiskCache,
    budgetBytes,
  };
}

export type MediaCache = ReturnType<typeof createMediaCache>;
