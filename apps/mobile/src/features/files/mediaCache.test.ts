import { describe, expect, it } from "vitest";
import { createMirrorDb, serverIdHash } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import {
  createMediaCache,
  DEFAULT_LRU_TOUCH_THROTTLE_MS,
  DEFAULT_MEDIA_BUDGET_BYTES,
  extensionForMime,
  mimeForPath,
  type MediaFileSystem,
} from "./mediaCache";
import { createServerImageLoader, withThumbWidth } from "./serverImageLoader";

function createContainerMediaFs(initialRoot: string) {
  let documentRoot = initialRoot;
  let cacheRoot = initialRoot.replace(/\/Documents$/, "/Library/Caches");
  const files = new Map<string, Uint8Array>();
  const deletedDirs: string[] = [];

  const existsSync = (path: string): boolean => {
    const bytes = files.get(path);
    return bytes !== undefined && bytes.byteLength > 0;
  };

  const resolveUri = (storedPath: string): string => {
    if (!storedPath.startsWith("file://") && !storedPath.startsWith("/")) {
      return `${documentRoot}/${storedPath}`;
    }
    if (existsSync(storedPath)) return storedPath;
    const match = /(?:^|\/)(media\/[^/]+\/[^/?#]+)$/.exec(storedPath);
    if (match?.[1]) {
      const docCandidate = `${documentRoot}/${match[1]}`;
      if (existsSync(docCandidate)) return docCandidate;
      const cacheCandidate = `${cacheRoot}/${match[1]}`;
      if (existsSync(cacheCandidate)) return cacheCandidate;
      return docCandidate;
    }
    return storedPath;
  };

  const fs: MediaFileSystem = {
    mediaDirFor: (hash) => `${documentRoot}/media/${hash}`,
    resolveUri,
    existsSync,
    exists: (path) => Promise.resolve(existsSync(resolveUri(path))),
    writeFile: (dir, filename, bytes) => {
      const full = `${dir}/${filename}`;
      files.set(full, bytes);
      return Promise.resolve(full);
    },
    copyFromUri: (srcUri, dir, filename) => {
      const bytes = files.get(srcUri);
      if (!bytes || bytes.byteLength === 0) {
        return Promise.reject(new Error(`Missing source file: ${srcUri}`));
      }
      const full = `${dir}/${filename}`;
      files.set(full, bytes.slice());
      return Promise.resolve({ uri: full, byteSize: bytes.byteLength });
    },
    readBytes: (path) => {
      const bytes = files.get(resolveUri(path));
      return bytes ? Promise.resolve(bytes.slice()) : Promise.reject(new Error("Missing file"));
    },
    readText: (path) => {
      const bytes = files.get(resolveUri(path));
      return bytes ? Promise.resolve(new TextDecoder().decode(bytes)) : Promise.reject(new Error("Missing file"));
    },
    deleteFile: (path) => {
      files.delete(resolveUri(path));
      return Promise.resolve();
    },
    deleteDir: (dir) => {
      deletedDirs.push(dir);
      const match = /(?:^|\/)media\/([^/]+)\/?$/.exec(dir);
      const targets = [dir];
      if (match?.[1]) {
        targets.push(`${documentRoot}/media/${match[1]}`, `${cacheRoot}/media/${match[1]}`);
      }
      for (const target of targets) {
        const prefix = `${target}/`;
        for (const key of [...files.keys()]) {
          if (key.startsWith(prefix)) files.delete(key);
        }
      }
      return Promise.resolve();
    },
  };

  function rotateContainerRoot(nextRoot: string) {
    const oldPrefix = `${documentRoot}/media/`;
    const nextCacheRoot = nextRoot.replace(/\/Documents$/, "/Library/Caches");
    const oldCachePrefix = `${cacheRoot}/media/`;
    for (const [key, value] of [...files.entries()]) {
      if (key.startsWith(oldPrefix)) {
        files.delete(key);
        files.set(`${nextRoot}/media/${key.slice(oldPrefix.length)}`, value);
      } else if (key.startsWith(oldCachePrefix)) {
        files.delete(key);
        files.set(`${nextCacheRoot}/media/${key.slice(oldCachePrefix.length)}`, value);
      }
    }
    documentRoot = nextRoot;
    cacheRoot = nextCacheRoot;
  }

  return { fs, files, deletedDirs, rotateContainerRoot, getDocumentRoot: () => documentRoot, getCacheRoot: () => cacheRoot };
}

describe("mediaCache (SQLite LRU + relative paths + server_id isolation)", () => {
  it("defaults to 512 MB budget, stores relative paths in SQLite, and evicts strictly by last_accessed_at ASC", async () => {
    expect(DEFAULT_MEDIA_BUDGET_BYTES).toBe(512 * 1024 * 1024);
    let clock = 1_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createContainerMediaFs("file:///var/mobile/Containers/Data/Application/UUID-1/Documents");
    const cache = createMediaCache({ mirror, fs: mem.fs, budgetBytes: 100, now: () => clock });
    const serverA = "machine:alpha";
    const serverB = "machine:beta";

    const pathA1 = await cache.put(serverA, "/uploads/1.png?w=480&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    clock += 100;
    const pathA2 = await cache.put(serverA, "/uploads/2.png?w=480&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    expect(pathA1.startsWith(`${mem.getDocumentRoot()}/media/${serverIdHash(serverA)}/`)).toBe(true);

    // SQLite stores a relative path so container UUID rotations never orphan rows.
    const rowA1 = mirror.getMediaEntry(serverA, "/uploads/1.png?w=480&fmt=webp");
    expect(rowA1?.localPath).toMatch(new RegExp(`^media/${serverIdHash(serverA)}/[0-9a-f]{32}\\.webp$`));

    // Server B has its own independent budget and namespace.
    clock += 100;
    const pathB1 = await cache.put(serverB, "/uploads/1.png?w=480&fmt=webp", new Uint8Array(90), { contentType: "image/webp" });
    expect(pathB1.startsWith(`${mem.getDocumentRoot()}/media/${serverIdHash(serverB)}/`)).toBe(true);

    // Touch A1 so A2 becomes the least recently accessed entry.
    clock += 100;
    expect(await cache.get(serverA, "/uploads/1.png?w=480&fmt=webp")).toBe(pathA1);

    // Adding A3 (40 bytes) brings A total to 120 > 100 -> evicts A2, keeps A1 & A3 & B1.
    clock += 100;
    const pathA3 = await cache.put(serverA, "/uploads/3.png?w=480&fmt=webp", new Uint8Array(40), { contentType: "image/webp" });
    expect(mem.files.has(pathA2)).toBe(false);
    expect(mem.files.has(pathA1)).toBe(true);
    expect(mem.files.has(pathA3)).toBe(true);
    expect(mem.files.has(pathB1)).toBe(true);
    expect(cache.getStats(serverA)).toEqual({ entryCount: 2, totalBytes: 80, budgetBytes: 100 });
    expect(cache.getStats(serverB)).toEqual({ entryCount: 1, totalBytes: 90, budgetBytes: 100 });

    // clearServer removes SQLite rows and directory for server A only.
    await cache.clearServer(serverA);
    expect(mem.deletedDirs).toEqual([`${mem.getDocumentRoot()}/media/${serverIdHash(serverA)}`]);
    expect(cache.getStats(serverA)).toEqual({ entryCount: 0, totalBytes: 0, budgetBytes: 100 });
    expect(mem.files.has(pathA1)).toBe(false);
    expect(mem.files.has(pathB1)).toBe(true);
    expect(cache.getStats(serverB).entryCount).toBe(1);

    adapter.closeSync();
  });

  it("survives iOS container UUID rotation and resolves legacy absolute cache URIs", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const uuid1 = "file:///var/mobile/Containers/Data/Application/UUID-1/Documents";
    const uuid2 = "file:///var/mobile/Containers/Data/Application/UUID-2/Documents";
    const mem = createContainerMediaFs(uuid1);
    const cache1 = createMediaCache({ mirror, fs: mem.fs });
    const sid = "machine:ios";

    const initialUri = await cache1.put(sid, "/uploads/photo.jpg?w=480&fmt=webp", new Uint8Array([1, 2, 3, 4]), {
      contentType: "image/webp",
    });
    const relPath = mirror.getMediaEntry(sid, "/uploads/photo.jpg?w=480&fmt=webp")!.localPath;
    expect(initialUri).toBe(`${uuid1}/${relPath}`);

    // Simulate a TestFlight update rotating the app container UUID.
    mem.rotateContainerRoot(uuid2);
    const cache2 = createMediaCache({ mirror, fs: mem.fs });
    expect(cache2.getSync(sid, "/uploads/photo.jpg?w=480&fmt=webp")).toBe(`${uuid2}/${relPath}`);
    expect(await cache2.get(sid, "/uploads/photo.jpg?w=480&fmt=webp")).toBe(`${uuid2}/${relPath}`);

    // Legacy absolute Library/Caches URI resolves after container UUID rotation.
    const hash = serverIdHash(sid);
    const legacyFile = `legacy.webp`;
    const legacyOldUri = `file:///var/mobile/Containers/Data/Application/UUID-1/Library/Caches/media/${hash}/${legacyFile}`;
    const legacyNewUri = `${mem.getCacheRoot()}/media/${hash}/${legacyFile}`;
    mem.files.set(legacyNewUri, new Uint8Array([9, 8, 7]));
    mirror.upsertMediaEntry(sid, {
      mediaKey: "/uploads/legacy.webp",
      localPath: legacyOldUri,
      mimeType: "image/webp",
      byteSize: 3,
    });
    expect(cache2.getSync(sid, "/uploads/legacy.webp")).toBe(legacyNewUri);

    // clearServer cleans both document and legacy cache directories for that server hash.
    await cache2.clearServer(sid);
    expect(mem.files.has(`${uuid2}/${relPath}`)).toBe(false);
    expect(mem.files.has(legacyNewUri)).toBe(false);

    adapter.closeSync();
  });

  it("throttles LRU touch writes on getSync, self-cleans missing files, and supports invalidate and putFromLocalFile", async () => {
    let clock = 100_000;
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createContainerMediaFs("file:///docs");
    const cache = createMediaCache({ mirror, fs: mem.fs, touchThrottleMs: DEFAULT_LRU_TOUCH_THROTTLE_MS, now: () => clock });
    const sid = "machine:hot";

    const srcUri = "file:///picker/clip.mp4";
    mem.files.set(srcUri, new Uint8Array([10, 20, 30, 40, 50]));
    const cachedUri = await cache.putFromLocalFile(sid, "/uploads/clip.mp4", srcUri, { contentType: "video/mp4" });
    expect(cachedUri.endsWith(".mp4")).toBe(true);
    const createdTs = mirror.getMediaEntry(sid, "/uploads/clip.mp4")!.lastAccessedAt;

    // Within 60s throttle window: no SQLite touch write.
    clock += 30_000;
    expect(cache.getSync(sid, "/uploads/clip.mp4")).toBe(cachedUri);
    expect(mirror.getMediaEntry(sid, "/uploads/clip.mp4")!.lastAccessedAt).toBe(createdTs);

    // Past 60s throttle window: timestamp advances.
    clock += 31_000;
    expect(cache.getSync(sid, "/uploads/clip.mp4")).toBe(cachedUri);
    expect(mirror.getMediaEntry(sid, "/uploads/clip.mp4")!.lastAccessedAt).toBe(new Date(clock).toISOString());

    // Missing file on disk self-cleans the SQLite entry on getSync.
    mem.files.delete(cachedUri);
    expect(cache.getSync(sid, "/uploads/clip.mp4")).toBeNull();
    expect(mirror.getMediaEntry(sid, "/uploads/clip.mp4")).toBeNull();

    // Explicit invalidate removes both disk bytes and SQLite entry.
    const reportUri = await cache.put(sid, "/uploads/report.html", new TextEncoder().encode("<h1>Hi</h1>"), {
      contentType: "text/html",
    });
    expect(await cache.readText(sid, "/uploads/report.html")).toBe("<h1>Hi</h1>");
    await cache.invalidate(sid, "/uploads/report.html");
    expect(mem.files.has(reportUri)).toBe(false);
    expect(mirror.getMediaEntry(sid, "/uploads/report.html")).toBeNull();

    adapter.closeSync();
  });

  it("maps MIME types and URL extensions across images, videos, audio, HTML, text, PDFs, and fallbacks", () => {
    expect(extensionForMime("image/webp")).toBe(".webp");
    expect(extensionForMime("image/png")).toBe(".png");
    expect(extensionForMime("image/heic")).toBe(".heic");
    expect(extensionForMime("image/jpeg")).toBe(".jpg");
    expect(extensionForMime("video/mp4")).toBe(".mp4");
    expect(extensionForMime("video/quicktime")).toBe(".mov");
    expect(extensionForMime("video/webm")).toBe(".webm");
    expect(extensionForMime("video/x-m4v")).toBe(".m4v");
    expect(extensionForMime("audio/mpeg")).toBe(".mp3");
    expect(extensionForMime("audio/mp4")).toBe(".m4a");
    expect(extensionForMime("audio/ogg")).toBe(".ogg");
    expect(extensionForMime("audio/wav")).toBe(".wav");
    expect(extensionForMime("text/html; charset=utf-8")).toBe(".html");
    expect(extensionForMime("text/plain")).toBe(".txt");
    expect(extensionForMime("text/markdown")).toBe(".md");
    expect(extensionForMime("application/json")).toBe(".json");
    expect(extensionForMime("text/csv")).toBe(".csv");
    expect(extensionForMime("application/pdf")).toBe(".pdf");
    expect(extensionForMime("application/octet-stream", "/uploads/bundle.zip?v=1")).toBe(".zip");
    expect(extensionForMime(null, "/api/artifacts/99")).toBe(".bin");

    expect(mimeForPath("/uploads/a.mov", null)).toBe("video/quicktime");
    expect(mimeForPath("/uploads/b.html", "application/octet-stream")).toBe("text/html");
    expect(mimeForPath("/uploads/c.md", null)).toBe("text/markdown");
    expect(mimeForPath("/uploads/d.log", null)).toBe("text/plain");
    expect(mimeForPath("/uploads/e.pdf", null)).toBe("application/pdf");
    expect(mimeForPath("/uploads/f?w=480&fmt=webp", null)).toBe("image/webp");
    expect(mimeForPath("/api/artifacts/42", null)).toBe("application/octet-stream");
  });

  it("requests ?w=480&fmt=webp thumbnails and falls back gracefully to ?w=480 then raw path", async () => {
    expect(withThumbWidth("/uploads/pic.png", 480, "webp")).toBe("/uploads/pic.png?w=480&fmt=webp");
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
    const uri = await loader.load("/uploads/pic.jpg", { thumbWidth: 480, thumbFormat: "webp" });
    expect(calls).toEqual(["/uploads/pic.jpg?w=480&fmt=webp", "/uploads/pic.jpg?w=480"]);
    expect(uri.startsWith("data:image/jpeg;base64,")).toBe(true);
  });
});
