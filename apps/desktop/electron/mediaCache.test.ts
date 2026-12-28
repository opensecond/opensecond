// @vitest-environment node
import fs from "node:fs";
import os from "node:os";
import path from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { IPC_CHANNELS } from "../src/shared/ipc.ts";
import {
  DesktopMediaCacheHost,
  handleMediaCacheIpc,
  normalizeMediaServerUrl,
  normalizeMediaUrlPath,
  type DesktopMediaCacheOptions,
} from "./mediaCache.ts";
import { folderForServer } from "./snapshotCache.ts";

const tempDirs: string[] = [];

function makeCache(options?: DesktopMediaCacheOptions): { root: string; host: DesktopMediaCacheHost } {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), "opensecond-media-cache-"));
  tempDirs.push(root);
  return { root, host: new DesktopMediaCacheHost(root, options) };
}

function bytesOf(text: string): Uint8Array {
  return new TextEncoder().encode(text);
}

function textOf(bytes: Uint8Array): string {
  return new TextDecoder().decode(bytes);
}

afterEach(() => {
  while (tempDirs.length > 0) {
    const dir = tempDirs.pop();
    if (dir) fs.rmSync(dir, { recursive: true, force: true });
  }
});

describe("DesktopMediaCacheHost", () => {
  it("supports hit/miss, preserves mimeType, and persists across host reload", () => {
    let clock = 1_000;
    const { root, host } = makeCache({ now: () => clock++ });
    const server = "https://alpha.example.com";

    // Miss on empty cache must not create directories on disk.
    expect(host.get(server, "/uploads/pic.png")).toBeNull();
    expect(fs.existsSync(path.join(root, "index.json"))).toBe(false);

    expect(host.put(server, "/uploads/pic.png", bytesOf("png-bytes"), "image/png")).toBe(true);
    const hit = host.get(`${server}/`, "/uploads/pic.png");
    expect(hit).not.toBeNull();
    expect(hit?.mimeType).toBe("image/png");
    expect(textOf(hit!.bytes)).toBe("png-bytes");

    // Reload from disk with a brand-new host instance.
    const reloaded = new DesktopMediaCacheHost(root, { now: () => clock++ });
    const persisted = reloaded.get(server, "/uploads/pic.png");
    expect(persisted?.mimeType).toBe("image/png");
    expect(textOf(persisted!.bytes)).toBe("png-bytes");
  });

  it("evicts least-recently-used entries over maxTotalBytes and refreshes recency on get", () => {
    const { root, host } = makeCache({ maxTotalBytes: 25, maxItemBytes: 15, now: () => 1_000 });
    const server = "https://lru.example.com";

    expect(host.put(server, "/uploads/a.bin", bytesOf("aaaaaaaaaa"))).toBe(true); // 10 B
    expect(host.put(server, "/uploads/b.bin", bytesOf("bbbbbbbbbb"))).toBe(true); // 10 B (total 20 B)

    // Access A so B becomes the LRU entry (same clock timestamp tests insertion-order persistence).
    expect(textOf(host.get(server, "/uploads/a.bin")!.bytes)).toBe("aaaaaaaaaa");

    // Reload before inserting C to verify LRU order persists across reload.
    const reloaded = new DesktopMediaCacheHost(root, { maxTotalBytes: 25, maxItemBytes: 15, now: () => 1_000 });
    expect(reloaded.put(server, "/uploads/c.bin", bytesOf("cccccccccc"))).toBe(true); // 30 -> evict B

    expect(reloaded.get(server, "/uploads/b.bin")).toBeNull();
    expect(textOf(reloaded.get(server, "/uploads/a.bin")!.bytes)).toBe("aaaaaaaaaa");
    expect(textOf(reloaded.get(server, "/uploads/c.bin")!.bytes)).toBe("cccccccccc");

    // Items exceeding maxItemBytes or empty items are rejected.
    expect(reloaded.put(server, "/uploads/empty.bin", new Uint8Array(0))).toBe(false);
    expect(reloaded.put(server, "/uploads/huge.bin", new Uint8Array(16))).toBe(false);
  });

  it("isolates clearServer per server and wipes everything on clearAll", () => {
    const { root, host } = makeCache();
    const serverA = "https://alpha.example.com";
    const serverB = "https://beta.example.com";

    expect(host.put(serverA, "/uploads/shared.png", bytesOf("alpha"))).toBe(true);
    expect(host.put(serverB, "/uploads/shared.png", bytesOf("beta"))).toBe(true);

    host.clearServer(serverA);
    expect(host.get(serverA, "/uploads/shared.png")).toBeNull();
    expect(textOf(host.get(serverB, "/uploads/shared.png")!.bytes)).toBe("beta");
    expect(fs.existsSync(path.join(root, folderForServer(serverA)))).toBe(false);
    expect(fs.existsSync(path.join(root, folderForServer(serverB)))).toBe(true);

    host.clearAll();
    expect(fs.existsSync(root)).toBe(false);
    expect(host.get(serverB, "/uploads/shared.png")).toBeNull();
  });

  it("enforces POSIX 0700 directory and 0600 file permissions", () => {
    if (process.platform === "win32") return;
    const { root, host } = makeCache();
    const server = "https://perms.example.com";

    expect(host.put(server, "/uploads/secret.png", bytesOf("secret"), "image/png")).toBe(true);
    const serverDir = path.join(root, folderForServer(server));
    expect(fs.statSync(root).mode & 0o777).toBe(0o700);
    expect(fs.statSync(serverDir).mode & 0o777).toBe(0o700);
    expect(fs.statSync(path.join(root, "index.json")).mode & 0o777).toBe(0o600);
    const files = fs.readdirSync(serverDir);
    expect(files).toHaveLength(1);
    expect(fs.statSync(path.join(serverDir, files[0]!)).mode & 0o777).toBe(0o600);
  });

  it("rejects invalid server URLs, unsupported schemes, and path traversal attempts", () => {
    const { root, host } = makeCache();

    for (const badServer of ["", "   ", "not-a-url", "file:///etc/passwd", "javascript:alert(1)"]) {
      expect(normalizeMediaServerUrl(badServer)).toBeNull();
      expect(host.put(badServer, "/uploads/a.png", bytesOf("x"))).toBe(false);
      expect(host.get(badServer, "/uploads/a.png")).toBeNull();
    }

    const validServer = "https://safe.example.com";
    for (const badPath of [
      "",
      "   ",
      "../etc/passwd",
      "foo/bar.png",
      "/uploads/../secret",
      "/uploads/%2e%2e/secret",
      "/uploads/%2E%2E/secret",
      "/uploads\\..\\secret",
      "/uploads/a\x00b.png",
      "//evil.example.com/x.png",
      "file:///etc/passwd",
      "javascript:alert(1)",
      "data:image/png;base64,AA==",
      "blob:https://safe.example.com/123",
      "preview://demo.png",
    ]) {
      expect(normalizeMediaUrlPath(badPath)).toBeNull();
      expect(host.put(validServer, badPath, bytesOf("x"))).toBe(false);
      expect(host.get(validServer, badPath)).toBeNull();
    }

    expect(fs.existsSync(path.join(root, "index.json"))).toBe(false);
    expect(normalizeMediaUrlPath("/uploads/ok.png?v=1")).toBe("/uploads/ok.png?v=1");
    expect(normalizeMediaUrlPath(`opensecond-home://${"a".repeat(32)}/uploads/ok.png`)).toBe(
      `opensecond-home://${"a".repeat(32)}/uploads/ok.png`,
    );
  });

  it("dispatches validated requests through handleMediaCacheIpc", () => {
    const { host } = makeCache();
    const serverUrl = "https://ipc.example.com";

    expect(handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_GET, null)).toBeNull();
    expect(handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_PUT, { serverUrl, urlPath: "/uploads/a.png", bytes: "bad" })).toBe(false);
    expect(
      handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_PUT, {
        serverUrl,
        urlPath: "/uploads/a.png",
        bytes: bytesOf("via-ipc").buffer,
        mimeType: "image/png",
      }),
    ).toBe(true);

    const entry = handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_GET, {
      serverUrl,
      urlPath: "/uploads/a.png",
    }) as { bytes: Uint8Array; mimeType?: string } | null;
    expect(entry?.mimeType).toBe("image/png");
    expect(textOf(entry!.bytes)).toBe("via-ipc");

    handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_CLEAR_SERVER, serverUrl);
    expect(handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_GET, { serverUrl, urlPath: "/uploads/a.png" })).toBeNull();

    handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_PUT, {
      serverUrl,
      urlPath: "/uploads/b.png",
      bytes: bytesOf("clear-all"),
    });
    handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_CLEAR_ALL, undefined);
    expect(handleMediaCacheIpc(host, IPC_CHANNELS.MEDIA_CACHE_GET, { serverUrl, urlPath: "/uploads/b.png" })).toBeNull();
  });
});
