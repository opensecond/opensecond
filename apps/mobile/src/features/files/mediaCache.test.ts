import { describe, expect, it } from "vitest";
import { createMirrorDb, serverIdHash } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createMediaCache, DEFAULT_MEDIA_BUDGET_BYTES, type MediaFileSystem } from "./mediaCache";
import { createServerImageLoader, withThumbWidth } from "./serverImageLoader";

function createMemoryMediaFs() {
  const files = new Map<string, Uint8Array>();
  const deletedDirs: string[] = [];
  const fs: MediaFileSystem = {
    mediaDirFor: (hash) => `/cache/media/${hash}`,
    exists: (path) => Promise.resolve(files.has(path)),
    writeFile: (dir, filename, bytes) => {
      const full = `${dir}/${filename}`;
      files.set(full, bytes);
      return Promise.resolve(full);
    },
    deleteFile: (path) => {
      files.delete(path);
      return Promise.resolve();
    },
    deleteDir: (dir) => {
      deletedDirs.push(dir);
      const prefix = `${dir}/`;
      for (const key of [...files.keys()]) {
        if (key.startsWith(prefix)) files.delete(key);
      }
      return Promise.resolve();
    },
  };
  return { fs, files, deletedDirs };
}

describe("mediaCache (SQLite LRU + server_id isolation)", () => {
  it("defaults to 150 MB budget, stores under <cache>/media/<server_id_hash>/, and evicts strictly by last_accessed_at ASC", async () => {
    expect(DEFAULT_MEDIA_BUDGET_BYTES).toBe(150 * 1024 * 1024);
    let clock = 1_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createMemoryMediaFs();
    const cache = createMediaCache({ mirror, fs: mem.fs, budgetBytes: 100, now: () => clock });
    const serverA = "machine:alpha";
    const serverB = "machine:beta";

    const pathA1 = await cache.put(serverA, "/uploads/1.png?w=400&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    clock += 100;
    const pathA2 = await cache.put(serverA, "/uploads/2.png?w=400&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    expect(pathA1.startsWith(`/cache/media/${serverIdHash(serverA)}/`)).toBe(true);

    // Server B has its own independent budget and namespace.
    clock += 100;
    const pathB1 = await cache.put(serverB, "/uploads/1.png?w=400&fmt=webp", new Uint8Array(90), { contentType: "image/webp" });
    expect(pathB1.startsWith(`/cache/media/${serverIdHash(serverB)}/`)).toBe(true);

    // Touch A1 so A2 becomes the least recently accessed entry.
    clock += 100;
    expect(await cache.get(serverA, "/uploads/1.png?w=400&fmt=webp")).toBe(pathA1);

    // Adding A3 (40 bytes) brings A total to 120 > 100 -> evicts A2 (oldest last_accessed_at), keeps A1 & A3 & B1.
    clock += 100;
    const pathA3 = await cache.put(serverA, "/uploads/3.png?w=400&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    expect(mem.files.has(pathA2)).toBe(false);
    expect(mem.files.has(pathA1)).toBe(true);
    expect(mem.files.has(pathA3)).toBe(true);
    expect(mem.files.has(pathB1)).toBe(true);
    expect(mirror.getMediaTotalBytes(serverA)).toBe(80);
    expect(mirror.getMediaTotalBytes(serverB)).toBe(90);

    // wipeServer removes SQLite rows and directory for server A only.
    await mirror.wipeServer(serverA);
    await cache.wipeServer(serverA);
    expect(mem.deletedDirs).toEqual([`/cache/media/${serverIdHash(serverA)}`]);
    expect(mirror.getMediaTotalBytes(serverA)).toBe(0);
    expect(mem.files.has(pathA1)).toBe(false);
    expect(mem.files.has(pathB1)).toBe(true);

    adapter.closeSync();
  });

  it("requests ?w=400&fmt=webp thumbnails and falls back gracefully to ?w=400 then raw path", async () => {
    expect(withThumbWidth("/uploads/pic.png", 400, "webp")).toBe("/uploads/pic.png?w=400&fmt=webp");
    const calls: string[] = [];
    const loader = createServerImageLoader({
      fetchResponse: (path) => {
        calls.push(path);
        if (path.includes("fmt=webp")) {
          return Promise.resolve({
            ok: false,
            status: 400,
            headers: { get: () => null },
            arrayBuffer: () => Promise.resolve(new ArrayBuffer(0)),
          });
        }
        return Promise.resolve({
          ok: true,
          status: 200,
          headers: { get: (n) => (n.toLowerCase() === "content-type" ? "image/jpeg" : null) },
          arrayBuffer: () => Promise.resolve(new Uint8Array([1, 2, 3]).buffer),
        });
      },
    });
    const uri = await loader.load("/uploads/pic.jpg", { thumbWidth: 400, thumbFormat: "webp" });
    expect(calls).toEqual(["/uploads/pic.jpg?w=400&fmt=webp", "/uploads/pic.jpg?w=400"]);
    expect(uri.startsWith("data:image/jpeg;base64,")).toBe(true);
  });
});
