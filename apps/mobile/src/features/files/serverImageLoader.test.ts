import { describe, expect, it, vi } from "vitest";
import {
  CHAT_THUMB_WIDTH_GRID,
  CHAT_THUMB_WIDTH_SINGLE,
  createServerImageLoader,
  resolveImageAspectRatio,
  resolveThumbHashPlaceholder,
  withThumbWidth,
} from "./serverImageLoader";

function binaryResponse(bytes: Uint8Array, status = 200, contentType = "image/png") {
  return {
    ok: status >= 200 && status < 300,
    status,
    headers: { get: (name: string) => (name.toLowerCase() === "content-type" ? contentType : null) },
    arrayBuffer: async () => bytes.slice().buffer,
  };
}

describe("serverImageLoader", () => {
  it("appends thumbnail width only to /uploads paths without an existing w parameter", () => {
    expect(withThumbWidth("/uploads/pic.png", 440)).toBe("/uploads/pic.png?w=440");
    expect(withThumbWidth("/uploads/pic.png?v=1", 440)).toBe("/uploads/pic.png?v=1&w=440");
    expect(withThumbWidth("/uploads/pic.png?w=200", 440)).toBe("/uploads/pic.png?w=200");
    expect(withThumbWidth("/api/artifacts/9", 440)).toBe("/api/artifacts/9");
    expect(withThumbWidth("/uploads/pic.png", 0)).toBe("/uploads/pic.png");
  });

  it("loads through transport, caches in memory, and deduplicates concurrent loads", async () => {
    const fetchResponse = vi.fn(async () => binaryResponse(new Uint8Array([1, 2, 3])));
    const loader = createServerImageLoader({ fetchResponse });
    const [a, b] = await Promise.all([
      loader.load("/uploads/a.png", { thumbWidth: CHAT_THUMB_WIDTH_GRID }),
      loader.load("/uploads/a.png", { thumbWidth: CHAT_THUMB_WIDTH_GRID }),
    ]);
    expect(a).toBe(b);
    expect(a).toBe("data:image/png;base64,AQID");
    expect(fetchResponse).toHaveBeenCalledTimes(1);
    expect(fetchResponse).toHaveBeenCalledWith("/uploads/a.png?w=240", undefined);
    expect(loader.getCachedUri("/uploads/a.png?w=240")).toBe(a);
    loader.clearMemoryCache();
    expect(loader.getCachedUri("/uploads/a.png?w=240")).toBeNull();
  });

  it("falls back gracefully to the raw path when ?w= thumbnail is unavailable", async () => {
    const calls: string[] = [];
    const loader = createServerImageLoader({
      fetchResponse: async (path) => {
        calls.push(path);
        return path.includes("?w=") ? binaryResponse(new Uint8Array(), 404) : binaryResponse(new Uint8Array([4, 5, 6]), 200, "image/webp");
      },
    });
    const uri = await loader.load("/uploads/photo.webp", { thumbWidth: CHAT_THUMB_WIDTH_SINGLE });
    expect(calls).toEqual(["/uploads/photo.webp?w=480", "/uploads/photo.webp"]);
    expect(uri).toBe("data:image/webp;base64,BAUG");
  });

  it("uses disk cache hits before hitting transport and supports synchronous cold-start reads", async () => {
    const disk = new Map<string, string>();
    const thumbReq = withThumbWidth("/uploads/prefetched.png", CHAT_THUMB_WIDTH_SINGLE, "webp");
    disk.set(thumbReq, "file:///docs/media/srv/prefetched.webp");
    const fetchResponse = vi.fn(async () => binaryResponse(new Uint8Array([7])));
    const diskCache = {
      getSync: vi.fn((key: string) => disk.get(key) ?? null),
      get: vi.fn(async (key: string) => disk.get(key) ?? null),
      put: vi.fn(async (key: string) => {
        const uri = `file:///docs/media/srv/${key.length}.webp`;
        disk.set(key, uri);
        return uri;
      }),
      invalidate: vi.fn(async (key: string) => {
        disk.delete(key);
      }),
    };
    const loader = createServerImageLoader({ fetchResponse, diskCache });
    expect(loader.getCachedUri(thumbReq, "/uploads/prefetched.png")).toBe("file:///docs/media/srv/prefetched.webp");
    // Second call hits memory cache without re-querying diskCache.getSync.
    expect(diskCache.getSync).toHaveBeenCalledTimes(1);
    expect(loader.getCachedUri(thumbReq, "/uploads/prefetched.png")).toBe("file:///docs/media/srv/prefetched.webp");
    expect(diskCache.getSync).toHaveBeenCalledTimes(1);

    // After memory wipe (cold start), sync lookup hits disk again and re-populates memory.
    loader.clearMemoryCache();
    expect(loader.getCachedUri(thumbReq, "/uploads/prefetched.png")).toBe("file:///docs/media/srv/prefetched.webp");
    expect(await loader.load("/uploads/prefetched.png", { thumbWidth: CHAT_THUMB_WIDTH_SINGLE, thumbFormat: "webp" })).toBe(
      "file:///docs/media/srv/prefetched.webp",
    );
    expect(fetchResponse).not.toHaveBeenCalled();
    expect(diskCache.put).not.toHaveBeenCalled();
  });

  it("serves a cached full original for thumbnail requests and invalidates both when pointing to the same broken URI", async () => {
    const disk = new Map<string, string>([["/uploads/sent.jpg", "file:///docs/media/srv/sent.jpg"]]);
    const fetchResponse = vi.fn(async () => binaryResponse(new Uint8Array([8, 9]), 200, "image/webp"));
    const diskCache = {
      getSync: (key: string) => disk.get(key) ?? null,
      get: async (key: string) => disk.get(key) ?? null,
      put: async (key: string) => {
        const uri = `file:///docs/media/srv/refetched-${key.includes("w=") ? "thumb" : "full"}.webp`;
        disk.set(key, uri);
        return uri;
      },
      invalidate: vi.fn(async (key: string) => {
        disk.delete(key);
      }),
    };
    const loader = createServerImageLoader({ fetchResponse, diskCache });
    const thumbReq = withThumbWidth("/uploads/sent.jpg", CHAT_THUMB_WIDTH_SINGLE, "webp");

    // Full original satisfies the thumb request synchronously and asynchronously with 0 network calls.
    expect(loader.getCachedUri(thumbReq, "/uploads/sent.jpg")).toBe("file:///docs/media/srv/sent.jpg");
    loader.clearMemoryCache();
    expect(await loader.load("/uploads/sent.jpg", { thumbWidth: CHAT_THUMB_WIDTH_SINGLE, thumbFormat: "webp" })).toBe(
      "file:///docs/media/srv/sent.jpg",
    );
    expect(fetchResponse).not.toHaveBeenCalled();

    // Invalidating the thumb entry also invalidates the original when both reference the same broken file URI.
    await loader.invalidate(thumbReq, "/uploads/sent.jpg");
    expect(disk.has(thumbReq)).toBe(false);
    expect(disk.has("/uploads/sent.jpg")).toBe(false);

    const refetched = await loader.load("/uploads/sent.jpg", { thumbWidth: CHAT_THUMB_WIDTH_SINGLE, thumbFormat: "webp" });
    expect(refetched).toBe("file:///docs/media/srv/refetched-thumb.webp");
    expect(fetchResponse).toHaveBeenCalledTimes(1);
  });

  it("finds cached fallback thumbnails for progressive fullscreen views without mutating full-res cache", () => {
    const disk = new Map<string, string>([[withThumbWidth("/uploads/grid.png", CHAT_THUMB_WIDTH_GRID, "webp"), "file:///docs/grid.webp"]]);
    const loader = createServerImageLoader({
      fetchResponse: async () => binaryResponse(new Uint8Array([1])),
      diskCache: {
        getSync: (key) => disk.get(key) ?? null,
        get: async (key) => disk.get(key) ?? null,
        put: async () => "file:///docs/out.png",
      },
    });
    expect(loader.getCachedUri("/uploads/grid.png")).toBeNull();
    expect(loader.getFallbackCachedUri("/uploads/grid.png")).toBe("file:///docs/grid.webp");
    expect(loader.getCachedUri("/uploads/grid.png")).toBeNull();

    disk.set(withThumbWidth("/uploads/grid.png", CHAT_THUMB_WIDTH_SINGLE, "webp"), "file:///docs/single.webp");
    expect(loader.getFallbackCachedUri("/uploads/grid.png")).toBe("file:///docs/single.webp");
  });

  it("exposes ThumbHash placeholder and aspect ratio helpers", () => {
    expect(resolveThumbHashPlaceholder(null)).toBeNull();
    expect(resolveThumbHashPlaceholder("invalid")).toBeNull();
    expect(resolveImageAspectRatio({ width: 800, height: 400 })).toBe(2);
    expect(resolveImageAspectRatio({ width: null, height: null, thumbhash: null })).toBeNull();
  });
});
