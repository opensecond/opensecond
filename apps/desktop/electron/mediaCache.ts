import crypto from "node:crypto";
import fs from "node:fs";
import path from "node:path";
import { IPC_CHANNELS, type MediaCacheEntry, type MediaCacheGetRequest } from "../src/shared/ipc.ts";
import { SEALED_HOME_PROTOCOL } from "../src/shared/sealedHome.ts";
import { normalizeServerKey } from "./credentials.ts";
import { folderForServer } from "./snapshotCache.ts";

export const DEFAULT_MEDIA_CACHE_MAX_BYTES = 256 * 1024 * 1024;
export const DEFAULT_MEDIA_CACHE_MAX_ITEM_BYTES = 32 * 1024 * 1024;

const INDEX_VERSION = 1;
const MAX_URL_PATH_LENGTH = 4096;
const ALLOWED_PROTOCOLS = new Set(["http:", "https:", SEALED_HOME_PROTOCOL]);
const HASH_KEY_RE = /^[0-9a-f]{64}$/;
const SERVER_FOLDER_RE = /^[0-9a-f]{32}$/;
const CONTROL_CHAR_RE = /[\x00-\x1f\x7f]/; // eslint-disable-line no-control-regex -- intentionally rejects ASCII control chars in cache keys

export type MediaCacheIpcChannel =
  | typeof IPC_CHANNELS.MEDIA_CACHE_GET
  | typeof IPC_CHANNELS.MEDIA_CACHE_PUT
  | typeof IPC_CHANNELS.MEDIA_CACHE_CLEAR_SERVER
  | typeof IPC_CHANNELS.MEDIA_CACHE_CLEAR_ALL;

export interface DesktopMediaCacheOptions {
  maxTotalBytes?: number;
  maxItemBytes?: number;
  now?: () => number;
}

interface MediaCacheIndexEntry {
  key: string;
  serverFolder: string;
  size: number;
  lastAccessMs: number;
  mimeType?: string;
}

interface StoredMediaCacheIndex {
  version: number;
  entries: MediaCacheIndexEntry[];
}

function hasUnsafePathSegments(raw: string): boolean {
  if (CONTROL_CHAR_RE.test(raw) || raw.includes("\\")) return true;
  const pathOnly = raw.split("?")[0]?.split("#")[0] ?? "";
  const segments = pathOnly.split("/");
  if (segments.some((seg) => seg === "..")) return true;
  let decoded: string;
  try {
    decoded = decodeURIComponent(pathOnly);
  } catch {
    return true;
  }
  if (CONTROL_CHAR_RE.test(decoded) || decoded.includes("\\")) return true;
  return decoded.split("/").some((seg) => seg === "..");
}

/** Validates and normalizes a server URL allowed to own entries in the desktop media disk cache. */
export function normalizeMediaServerUrl(serverUrl: string): string | null {
  if (typeof serverUrl !== "string") return null;
  const trimmed = serverUrl.trim();
  if (!trimmed || CONTROL_CHAR_RE.test(trimmed)) return null;
  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (!ALLOWED_PROTOCOLS.has(parsed.protocol) || !parsed.host) return null;
  try {
    return normalizeServerKey(trimmed);
  } catch {
    return null;
  }
}

/** Validates and normalizes a relative `/...` or absolute `http(s)`/`opensecond-home` media URL path without traversal. */
export function normalizeMediaUrlPath(urlPath: string): string | null {
  if (typeof urlPath !== "string") return null;
  const trimmed = urlPath.trim();
  if (!trimmed || trimmed.length > MAX_URL_PATH_LENGTH) return null;
  if (CONTROL_CHAR_RE.test(trimmed) || trimmed.includes("\\")) return null;
  if (trimmed.startsWith("//")) return null;

  if (trimmed.startsWith("/")) {
    if (hasUnsafePathSegments(trimmed)) return null;
    let parsed: URL;
    try {
      parsed = new URL(trimmed, "http://media.local");
    } catch {
      return null;
    }
    if (hasUnsafePathSegments(parsed.pathname)) return null;
    return `${parsed.pathname}${parsed.search}`;
  }

  let parsed: URL;
  try {
    parsed = new URL(trimmed);
  } catch {
    return null;
  }
  if (!ALLOWED_PROTOCOLS.has(parsed.protocol) || !parsed.host) return null;
  if (hasUnsafePathSegments(trimmed) || hasUnsafePathSegments(parsed.pathname)) return null;
  const origin = parsed.origin === "null" ? `${parsed.protocol}//${parsed.host}` : parsed.origin;
  return `${origin}${parsed.pathname}${parsed.search}`;
}

function sha256Hex(input: string): string {
  return crypto.createHash("sha256").update(input, "utf8").digest("hex");
}

function ensurePrivateDir(dir: string): void {
  fs.mkdirSync(dir, { recursive: true, mode: 0o700 });
  try {
    fs.chmodSync(dir, 0o700);
  } catch {
    // Ignore chmod failures on non-POSIX filesystems
  }
}

function writePrivateFileAtomic(filePath: string, data: Uint8Array | string): void {
  ensurePrivateDir(path.dirname(filePath));
  const tmpPath = `${filePath}.${process.pid}.${Math.random().toString(36).slice(2, 8)}.tmp`;
  try {
    if (typeof data === "string") {
      fs.writeFileSync(tmpPath, data, { encoding: "utf8", mode: 0o600 });
    } else {
      fs.writeFileSync(tmpPath, data, { mode: 0o600 });
    }
    fs.renameSync(tmpPath, filePath);
    try {
      fs.chmodSync(filePath, 0o600);
    } catch {
      // Ignore chmod failures on non-POSIX filesystems
    }
  } catch (err) {
    try {
      fs.rmSync(tmpPath, { force: true });
    } catch {
      // Ignore temp file cleanup error
    }
    throw err;
  }
}

function normalizePositiveCap(value: number | undefined, fallback: number): number {
  if (value === undefined) return fallback;
  if (typeof value !== "number" || !Number.isFinite(value) || value <= 0) return fallback;
  return Math.floor(value);
}

/**
 * Persistent owner-only (`0700` dir / `0600` file) SHA-256 keyed media disk cache
 * with bounded LRU eviction and fail-open filesystem error handling.
 */
export class DesktopMediaCacheHost {
  private readonly maxTotalBytes: number;
  private readonly maxItemBytes: number;
  private readonly now: () => number;
  private readonly entries = new Map<string, MediaCacheIndexEntry>();
  private totalBytes = 0;
  private loaded = false;

  constructor(
    private readonly rootDir: string,
    options: DesktopMediaCacheOptions = {},
  ) {
    this.maxTotalBytes = normalizePositiveCap(options.maxTotalBytes, DEFAULT_MEDIA_CACHE_MAX_BYTES);
    this.maxItemBytes = normalizePositiveCap(options.maxItemBytes, DEFAULT_MEDIA_CACHE_MAX_ITEM_BYTES);
    this.now = options.now ?? (() => Date.now());
  }

  private indexPath(): string {
    return path.join(this.rootDir, "index.json");
  }

  private itemPath(serverFolder: string, key: string): string {
    return path.join(this.rootDir, serverFolder, `${key}.bin`);
  }

  private resolveKey(serverUrl: string, urlPath: string): { serverFolder: string; key: string } | null {
    const normServer = normalizeMediaServerUrl(serverUrl);
    const normPath = normalizeMediaUrlPath(urlPath);
    if (!normServer || !normPath) return null;
    const serverFolder = folderForServer(normServer);
    if (!SERVER_FOLDER_RE.test(serverFolder)) return null;
    const key = sha256Hex(`${normServer}\0${normPath}`);
    return { serverFolder, key };
  }

  private ensureLoaded(): void {
    if (this.loaded) return;
    this.loaded = true;
    this.entries.clear();
    this.totalBytes = 0;
    try {
      const raw = fs.readFileSync(this.indexPath(), "utf8");
      const parsed = JSON.parse(raw) as Partial<StoredMediaCacheIndex>;
      if (parsed?.version !== INDEX_VERSION || !Array.isArray(parsed.entries)) return;
      for (const item of parsed.entries) {
        if (!item || typeof item !== "object") continue;
        if (typeof item.key !== "string" || !HASH_KEY_RE.test(item.key)) continue;
        if (typeof item.serverFolder !== "string" || !SERVER_FOLDER_RE.test(item.serverFolder)) continue;
        if (typeof item.size !== "number" || !Number.isInteger(item.size) || item.size <= 0) continue;
        if (typeof item.lastAccessMs !== "number" || !Number.isFinite(item.lastAccessMs)) continue;
        const entry: MediaCacheIndexEntry = {
          key: item.key,
          serverFolder: item.serverFolder,
          size: item.size,
          lastAccessMs: item.lastAccessMs,
          ...(typeof item.mimeType === "string" && item.mimeType.trim() ? { mimeType: item.mimeType.trim() } : {}),
        };
        const prev = this.entries.get(entry.key);
        if (prev) {
          this.totalBytes -= prev.size;
          this.entries.delete(entry.key);
        }
        this.entries.set(entry.key, entry);
        this.totalBytes += entry.size;
      }
    } catch {
      // Missing or corrupt index: fail open with an empty index
    }
  }

  private persistIndexQuietly(): void {
    try {
      const payload: StoredMediaCacheIndex = {
        version: INDEX_VERSION,
        entries: [...this.entries.values()],
      };
      writePrivateFileAtomic(this.indexPath(), JSON.stringify(payload));
    } catch {
      // Fail open on index write failure
    }
  }

  private removeFileQuietly(filePath: string): void {
    try {
      fs.rmSync(filePath, { force: true });
    } catch {
      // Ignore cleanup errors
    }
  }

  private evictIfNeeded(keepKey: string): void {
    for (const [key, entry] of this.entries) {
      if (this.totalBytes <= this.maxTotalBytes) break;
      if (key === keepKey) continue;
      this.entries.delete(key);
      this.totalBytes -= entry.size;
      this.removeFileQuietly(this.itemPath(entry.serverFolder, entry.key));
    }
  }

  get(serverUrl: string, urlPath: string): MediaCacheEntry | null {
    const resolved = this.resolveKey(serverUrl, urlPath);
    if (!resolved) return null;
    this.ensureLoaded();
    const entry = this.entries.get(resolved.key);
    if (!entry || entry.serverFolder !== resolved.serverFolder) return null;

    let buf: Buffer;
    try {
      buf = fs.readFileSync(this.itemPath(entry.serverFolder, entry.key));
    } catch {
      this.entries.delete(resolved.key);
      this.totalBytes -= entry.size;
      this.persistIndexQuietly();
      return null;
    }

    const touched: MediaCacheIndexEntry = {
      ...entry,
      size: buf.byteLength,
      lastAccessMs: this.now(),
    };
    this.totalBytes = this.totalBytes - entry.size + touched.size;
    this.entries.delete(resolved.key);
    this.entries.set(resolved.key, touched);
    this.persistIndexQuietly();

    return {
      bytes: new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength),
      ...(touched.mimeType ? { mimeType: touched.mimeType } : {}),
    };
  }

  put(serverUrl: string, urlPath: string, bytes: Uint8Array, mimeType?: string): boolean {
    const resolved = this.resolveKey(serverUrl, urlPath);
    if (!resolved) return false;
    if (!(bytes instanceof Uint8Array)) return false;
    const size = bytes.byteLength;
    if (size === 0 || size > this.maxItemBytes || size > this.maxTotalBytes) return false;

    this.ensureLoaded();
    const targetPath = this.itemPath(resolved.serverFolder, resolved.key);
    try {
      writePrivateFileAtomic(targetPath, bytes);
    } catch {
      return false;
    }

    const existing = this.entries.get(resolved.key);
    if (existing) {
      this.totalBytes -= existing.size;
      this.entries.delete(resolved.key);
    }

    const cleanMime = typeof mimeType === "string" && mimeType.trim() ? mimeType.trim() : undefined;
    const next: MediaCacheIndexEntry = {
      key: resolved.key,
      serverFolder: resolved.serverFolder,
      size,
      lastAccessMs: this.now(),
      ...(cleanMime ? { mimeType: cleanMime } : {}),
    };
    this.entries.set(resolved.key, next);
    this.totalBytes += size;
    this.evictIfNeeded(resolved.key);
    this.persistIndexQuietly();
    return true;
  }

  clearServer(serverUrl: string): void {
    const normServer = normalizeMediaServerUrl(serverUrl);
    if (!normServer) return;
    const serverFolder = folderForServer(normServer);
    if (!SERVER_FOLDER_RE.test(serverFolder)) return;

    this.ensureLoaded();
    let changed = false;
    for (const [key, entry] of this.entries) {
      if (entry.serverFolder === serverFolder) {
        this.entries.delete(key);
        this.totalBytes -= entry.size;
        changed = true;
      }
    }
    if (this.totalBytes < 0) this.totalBytes = 0;

    try {
      fs.rmSync(path.join(this.rootDir, serverFolder), { recursive: true, force: true });
    } catch {
      // Fail open on cleanup failure
    }
    if (changed && fs.existsSync(this.rootDir)) {
      this.persistIndexQuietly();
    }
  }

  clearAll(): void {
    this.entries.clear();
    this.totalBytes = 0;
    this.loaded = true;
    try {
      fs.rmSync(this.rootDir, { recursive: true, force: true });
    } catch {
      // Fail open on cleanup failure
    }
  }
}

/** Validates and dispatches `mediaCache:*` IPC calls inside the lazy-loaded media cache chunk. */
export function handleMediaCacheIpc(host: DesktopMediaCacheHost, channel: MediaCacheIpcChannel, rawReq: unknown): unknown {
  switch (channel) {
    case IPC_CHANNELS.MEDIA_CACHE_GET: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return null;
      const req = rawReq as Partial<MediaCacheGetRequest>;
      if (typeof req.serverUrl !== "string" || typeof req.urlPath !== "string") return null;
      return host.get(req.serverUrl, req.urlPath);
    }
    case IPC_CHANNELS.MEDIA_CACHE_PUT: {
      if (!rawReq || typeof rawReq !== "object" || Array.isArray(rawReq)) return false;
      const req = rawReq as { serverUrl?: unknown; urlPath?: unknown; bytes?: unknown; mimeType?: unknown };
      if (typeof req.serverUrl !== "string" || typeof req.urlPath !== "string") return false;
      const bytes = req.bytes instanceof Uint8Array ? req.bytes : req.bytes instanceof ArrayBuffer ? new Uint8Array(req.bytes) : null;
      if (!bytes) return false;
      return host.put(req.serverUrl, req.urlPath, bytes, typeof req.mimeType === "string" ? req.mimeType : undefined);
    }
    case IPC_CHANNELS.MEDIA_CACHE_CLEAR_SERVER: {
      if (typeof rawReq !== "string") return undefined;
      host.clearServer(rawReq);
      return undefined;
    }
    case IPC_CHANNELS.MEDIA_CACHE_CLEAR_ALL: {
      host.clearAll();
      return undefined;
    }
  }
}
