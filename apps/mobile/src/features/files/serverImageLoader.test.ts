import { describe, expect, it, vi } from "vitest";
import { createServerImageLoader, resolveImageAspectRatio, resolveThumbHashPlaceholder, withThumbWidth } from "./serverImageLoader";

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
      loader.load("/uploads/a.png", { thumbWidth: 240 }),
      loader.load("/uploads/a.png", { thumbWidth: 240 }),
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
    const uri = await loader.load("/uploads/photo.webp", { thumbWidth: 400 });
    expect(calls).toEqual(["/uploads/photo.webp?w=400", "/uploads/photo.webp"]);
    expect(uri).toBe("data:image/webp;base64,BAUG");
  });

  it("uses disk cache hits before hitting transport", async () => {
    const fetchResponse = vi.fn(async () => binaryResponse(new Uint8Array([7])));
    const diskCache = {
      get: vi.fn(async () => "file:///cache/thumb.png"),
      put: vi.fn(async () => "file:///cache/written.png"),
    };
    const loader = createServerImageLoader({ fetchResponse, diskCache });
    expect(await loader.load("/uploads/cached.png", { thumbWidth: 320 })).toBe("file:///cache/thumb.png");
    expect(fetchResponse).not.toHaveBeenCalled();
    expect(diskCache.put).not.toHaveBeenCalled();
  });

  it("exposes ThumbHash placeholder and aspect ratio helpers", () => {
    expect(resolveThumbHashPlaceholder(null)).toBeNull();
    expect(resolveThumbHashPlaceholder("invalid")).toBeNull();
    expect(resolveImageAspectRatio({ width: 800, height: 400 })).toBe(2);
    expect(resolveImageAspectRatio({ width: null, height: null, thumbhash: null })).toBeNull();
  });
});
