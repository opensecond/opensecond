import type { MediaCache } from "./mediaCache";

/** Maximum video size downloaded into the persistent local media cache (100 MB). */
export const MAX_CACHED_VIDEO_BYTES = 100 * 1024 * 1024;

export interface VideoPlaybackSource {
  uri: string;
  headers?: Record<string, string>;
}

export interface VideoCacheFetchResponse {
  ok: boolean;
  status: number;
  headers: { get(name: string): string | null };
  arrayBuffer(): Promise<ArrayBuffer>;
  body?: { cancel?: () => Promise<unknown> } | null;
}

export interface VideoCacheLoaderOptions {
  getServerId: () => string | null;
  mediaCache: Pick<MediaCache, "getSync" | "get" | "put">;
  fetchResponse: (path: string, signal?: AbortSignal) => Promise<VideoCacheFetchResponse>;
  fallbackSource: (path: string) => VideoPlaybackSource;
  maxCacheBytes?: number;
}

/**
 * Resolves server video paths to local `file://` URIs backed by `mediaCache`, fetching through
 * the authenticated transport (including sealed relay tunnels) on miss with a size guard and
 * streaming fallback for oversized or uncacheable videos.
 */
export function createVideoCacheLoader(options: VideoCacheLoaderOptions) {
  const maxCacheBytes = options.maxCacheBytes ?? MAX_CACHED_VIDEO_BYTES;
  const inFlight = new Map<string, Promise<VideoPlaybackSource>>();

  function getCachedSourceSync(path: string): VideoPlaybackSource | null {
    const sid = options.getServerId();
    if (!sid) return null;
    const uri = options.mediaCache.getSync(sid, path);
    return uri ? { uri } : null;
  }

  function resolveSource(path: string, signal?: AbortSignal): Promise<VideoPlaybackSource> {
    const sid = options.getServerId();
    if (!sid) {
      return Promise.resolve(options.fallbackSource(path));
    }
    const syncUri = options.mediaCache.getSync(sid, path);
    if (syncUri) {
      return Promise.resolve({ uri: syncUri });
    }
    const key = `${sid}\0${path}`;
    const existing = inFlight.get(key);
    if (existing) return existing;

    const work = (async (): Promise<VideoPlaybackSource> => {
      const diskUri = await options.mediaCache.get(sid, path).catch(() => null);
      if (diskUri) {
        return { uri: diskUri };
      }

      try {
        const response = await options.fetchResponse(path, signal);
        if (!response.ok) {
          return options.fallbackSource(path);
        }
        const lenHeader = response.headers.get("content-length");
        const declaredLen = lenHeader ? Number(lenHeader) : NaN;
        if (Number.isFinite(declaredLen) && declaredLen > maxCacheBytes) {
          await response.body?.cancel?.().catch(() => undefined);
          return options.fallbackSource(path);
        }
        const bytes = new Uint8Array(await response.arrayBuffer());
        if (bytes.byteLength === 0 || bytes.byteLength > maxCacheBytes) {
          return options.fallbackSource(path);
        }
        const cachedUri = await options.mediaCache.put(sid, path, bytes, {
          contentType: response.headers.get("content-type"),
          etag: response.headers.get("etag"),
        });
        return { uri: cachedUri };
      } catch (err) {
        if (signal?.aborted) {
          throw err;
        }
        return options.fallbackSource(path);
      }
    })().finally(() => {
      inFlight.delete(key);
    });

    inFlight.set(key, work);
    return work;
  }

  return {
    getCachedSourceSync,
    resolveSource,
    maxCacheBytes,
  };
}

export type VideoCacheLoader = ReturnType<typeof createVideoCacheLoader>;
