/** Appends `?w=<px>` (or `&w=<px>`) to `/uploads/...` paths when `thumbWidth` is positive and `w` is absent. */
export function withThumbWidth(path: string, thumbWidth?: number): string {
  if (!thumbWidth || !Number.isFinite(thumbWidth) || thumbWidth <= 0) return path;
  if (!/^\/uploads\//.test(path)) return path;
  const width = Math.max(1, Math.round(thumbWidth));
  const hashIdx = path.indexOf("#");
  const hash = hashIdx >= 0 ? path.slice(hashIdx) : "";
  const withoutHash = hashIdx >= 0 ? path.slice(0, hashIdx) : path;
  const qIdx = withoutHash.indexOf("?");
  if (qIdx >= 0) {
    const query = withoutHash.slice(qIdx + 1);
    const params = query.split("&").filter(Boolean);
    if (params.some((part) => part === "w" || part.startsWith("w="))) {
      return path;
    }
    const sep = query.length > 0 ? "&" : "";
    return `${withoutHash}${sep}w=${width}${hash}`;
  }
  return `${withoutHash}?w=${width}${hash}`;
}

export interface ServerImageDiskCache {
  get(key: string): Promise<string | null>;
  put(key: string, bytes: Uint8Array, contentType: string | null): Promise<string>;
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

  return {
    getCachedUri(requestPath: string): string | null {
      return memory.get(requestPath) ?? null;
    },

    async load(path: string, loadOptions?: { thumbWidth?: number; signal?: AbortSignal }): Promise<string> {
      const requestPath = withThumbWidth(path, loadOptions?.thumbWidth);
      const cached = memory.get(requestPath);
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
        }

        let response = await options.fetchResponse(requestPath, loadOptions?.signal);
        if (!response.ok && requestPath !== path) {
          response = await options.fetchResponse(path, loadOptions?.signal);
        }
        if (!response.ok) {
          throw new Error(`HTTP ${response.status}`);
        }
        const bytes = new Uint8Array(await response.arrayBuffer());
        const contentType = response.headers.get("content-type");
        const uri = options.diskCache
          ? await options.diskCache.put(requestPath, bytes, contentType)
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
