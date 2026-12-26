import { resolveImageAspectRatio, thumbHashToDataUri } from "./thumbHash";

export { resolveImageAspectRatio };

/** Canonical WebP thumbnail width for single chat photos and idle prefetch (2x of 240pt). */
export const CHAT_THUMB_WIDTH_SINGLE = 480;
/** Canonical WebP thumbnail width for multi-photo chat grids (2x of 120pt). */
export const CHAT_THUMB_WIDTH_GRID = 240;
/** Default thumbnail widths checked (highest quality first) for progressive fullscreen placeholders. */
export const FULLSCREEN_FALLBACK_THUMB_WIDTHS: readonly number[] = [CHAT_THUMB_WIDTH_SINGLE, CHAT_THUMB_WIDTH_GRID];

/** Resolves a ThumbHash string into a cached blurred PNG data URI placeholder for frame-0 rendering. */
export function resolveThumbHashPlaceholder(thumbhash?: string | null): string | null {
  return thumbHashToDataUri(thumbhash);
}

/** Appends `?w=<px>` (and optional `&fmt=<format>`) to `/uploads/...` paths when absent. */
export function withThumbWidth(path: string, thumbWidth?: number, thumbFormat?: "webp" | "jpeg" | null): string {
  if (!thumbWidth || !Number.isFinite(thumbWidth) || thumbWidth <= 0) return path;
  if (!/^\/uploads\//.test(path)) return path;
  const width = Math.max(1, Math.round(thumbWidth));
  const hashIdx = path.indexOf("#");
  const hash = hashIdx >= 0 ? path.slice(hashIdx) : "";
  const withoutHash = hashIdx >= 0 ? path.slice(0, hashIdx) : path;
  const qIdx = withoutHash.indexOf("?");
  if (qIdx >= 0) {
    const base = withoutHash.slice(0, qIdx);
    const query = withoutHash.slice(qIdx + 1);
    const params = query.split("&").filter(Boolean);
    const hasW = params.some((part) => part === "w" || part.startsWith("w="));
    const hasFmt = params.some((part) => part === "fmt" || part.startsWith("fmt="));
    if (!hasW) params.push(`w=${width}`);
    if (thumbFormat && !hasFmt) params.push(`fmt=${thumbFormat}`);
    return `${base}?${params.join("&")}${hash}`;
  }
  const suffix = thumbFormat ? `w=${width}&fmt=${thumbFormat}` : `w=${width}`;
  return `${withoutHash}?${suffix}${hash}`;
}

export interface ServerImageDiskCacheMetadata {
  etag?: string | null;
  width?: number | null;
  height?: number | null;
}

export interface ServerImageDiskCache {
  getSync?(key: string): string | null;
  get(key: string): Promise<string | null>;
  put(key: string, bytes: Uint8Array, contentType: string | null, metadata?: ServerImageDiskCacheMetadata): Promise<string>;
  invalidate?(key: string): Promise<void>;
}

export interface ServerImageLoaderOptions {
  fetchResponse: (
    path: string,
    signal?: AbortSignal,
  ) => Promise<{
    ok: boolean;
    status: number;
    headers: { get(name: string): string | null };
    arrayBuffer(): Promise<ArrayBuffer>;
  }>;
  diskCache?: ServerImageDiskCache;
  maxMemoryEntries?: number;
}

const BASE64_CHARS = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

function encodeBase64(bytes: Uint8Array): string {
  let out = "";
  for (let i = 0; i < bytes.length; i += 3) {
    const a = bytes[i]!;
    const b = i + 1 < bytes.length ? bytes[i + 1]! : 0;
    const c = i + 2 < bytes.length ? bytes[i + 2]! : 0;
    const triplet = (a << 16) | (b << 8) | c;
    out += BASE64_CHARS[(triplet >> 18) & 63]!;
    out += BASE64_CHARS[(triplet >> 12) & 63]!;
    out += i + 1 < bytes.length ? BASE64_CHARS[(triplet >> 6) & 63]! : "=";
    out += i + 2 < bytes.length ? BASE64_CHARS[triplet & 63]! : "=";
  }
  return out;
}

function guessMime(path: string, contentType: string | null): string {
  const clean = contentType?.split(";")[0]?.trim();
  if (clean && clean.startsWith("image/")) return clean;
  const lower = path.split("?")[0]?.toLowerCase() ?? "";
  if (lower.endsWith(".png")) return "image/png";
  if (lower.endsWith(".webp")) return "image/webp";
  if (lower.endsWith(".gif")) return "image/gif";
  if (lower.endsWith(".heic") || lower.endsWith(".heif")) return "image/heic";
  return "image/jpeg";
}

/**
 * Fetches images through the authenticated app transport (including sealed relay tunnels),
 * optionally requesting `?w=<px>` thumbnails with graceful fallback to the full image path.
 */
export function createServerImageLoader(options: ServerImageLoaderOptions) {
  const maxEntries = options.maxMemoryEntries ?? 96;
  const memory = new Map<string, string>();
  const inFlight = new Map<string, Promise<string>>();

  const remember = (key: string, uri: string) => {
    memory.delete(key);
    memory.set(key, uri);
    while (memory.size > maxEntries) {
      const oldest = memory.keys().next().value;
      if (oldest === undefined) break;
      memory.delete(oldest);
    }
  };

  function getCachedUri(requestPath: string, originalPath?: string): string | null {
    const memHit = memory.get(requestPath);
    if (memHit) return memHit;
    if (originalPath && originalPath !== requestPath) {
      const origMemHit = memory.get(originalPath);
      if (origMemHit) {
        remember(requestPath, origMemHit);
        return origMemHit;
      }
    }
    const diskHit = options.diskCache?.getSync?.(requestPath) ?? null;
    if (diskHit) {
      remember(requestPath, diskHit);
      return diskHit;
    }
    if (originalPath && originalPath !== requestPath) {
      const origDiskHit = options.diskCache?.getSync?.(originalPath) ?? null;
      if (origDiskHit) {
        remember(originalPath, origDiskHit);
        remember(requestPath, origDiskHit);
        return origDiskHit;
      }
    }
    return null;
  }

  function getFallbackCachedUri(path: string, candidateWidths: readonly number[] = FULLSCREEN_FALLBACK_THUMB_WIDTHS): string | null {
    for (const width of candidateWidths) {
      for (const fmt of ["webp", null] as const) {
        const candidate = withThumbWidth(path, width, fmt);
        if (candidate === path) continue;
        const hit = memory.get(candidate) ?? options.diskCache?.getSync?.(candidate) ?? null;
        if (hit) {
          remember(candidate, hit);
          return hit;
        }
      }
    }
    return null;
  }

  async function invalidate(requestPath: string, originalPath?: string): Promise<void> {
    const badUri = memory.get(requestPath) ?? options.diskCache?.getSync?.(requestPath) ?? null;
    memory.delete(requestPath);
    inFlight.delete(requestPath);
    const tasks: Promise<void>[] = [];
    if (options.diskCache?.invalidate) {
      tasks.push(options.diskCache.invalidate(requestPath));
    }
    if (originalPath && originalPath !== requestPath) {
      const origUri = memory.get(originalPath) ?? options.diskCache?.getSync?.(originalPath) ?? null;
      if (origUri !== null && (badUri === null || origUri === badUri)) {
        memory.delete(originalPath);
        inFlight.delete(originalPath);
        if (options.diskCache?.invalidate) {
          tasks.push(options.diskCache.invalidate(originalPath));
        }
      }
    }
    await Promise.allSettled(tasks);
  }

  return {
    getCachedUri,
    getFallbackCachedUri,
    invalidate,

    async load(
      path: string,
      loadOptions?: { thumbWidth?: number; thumbFormat?: "webp" | "jpeg" | null; signal?: AbortSignal },
    ): Promise<string> {
      const requestPath = withThumbWidth(path, loadOptions?.thumbWidth, loadOptions?.thumbFormat);
      const cached = getCachedUri(requestPath, path);
      if (cached) return cached;

      const existing = inFlight.get(requestPath);
      if (existing) return existing;

      const work = (async (): Promise<string> => {
        if (options.diskCache) {
          const fromDisk = await options.diskCache.get(requestPath).catch(() => null);
          if (fromDisk) {
            remember(requestPath, fromDisk);
            return fromDisk;
          }
          if (path !== requestPath) {
            const fullFromDisk = await options.diskCache.get(path).catch(() => null);
            if (fullFromDisk) {
              remember(path, fullFromDisk);
              remember(requestPath, fullFromDisk);
              return fullFromDisk;
            }
          }
        }

        const widthOnlyPath = loadOptions?.thumbFormat ? withThumbWidth(path, loadOptions?.thumbWidth) : requestPath;
        let response = await options.fetchResponse(requestPath, loadOptions?.signal);
        if (!response.ok && widthOnlyPath !== requestPath) {
          response = await options.fetchResponse(widthOnlyPath, loadOptions?.signal);
        }
        if (!response.ok && path !== requestPath && path !== widthOnlyPath) {
          response = await options.fetchResponse(path, loadOptions?.signal);
        }
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`);
        }
        const bytes = new Uint8Array(await response.arrayBuffer());
        const contentType = response.headers.get("content-type");
        const etag = response.headers.get("etag");
        const uri = options.diskCache
          ? await options.diskCache.put(requestPath, bytes, contentType, {
              etag,
              width: loadOptions?.thumbWidth ?? null,
            })
          : `data:${guessMime(requestPath, contentType)};base64,${encodeBase64(bytes)}`;
        remember(requestPath, uri);
        return uri;
      })().finally(() => {
        inFlight.delete(requestPath);
      });

      inFlight.set(requestPath, work);
      return work;
    },

    clearMemoryCache(): void {
      memory.clear();
    },
  };
}

export type ServerImageLoader = ReturnType<typeof createServerImageLoader>;
