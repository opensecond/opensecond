import { describe, expect, it, vi } from "vitest";
import { LINK_SCHEME } from "@/api";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { isReport, isReportPage, reportTapScript, reportTitle, sandboxed, stem, tappedLink, viewerKind } from "./files";
import { createMediaCache, type MediaFileSystem } from "./mediaCache";
import { createVideoCacheLoader } from "./videoCache";

vi.mock("expo-file-system", () => ({
  Directory: class {
    uri = "file:///cache/opensecond-files";
    exists = true;
    create() {}
  },
  File: class {
    uri = "file:///cache/opensecond-files/out";
    exists = false;
    size = 0;
    type = "";
    create() {}
    delete() {}
    async copy() {}
    async write() {}
    async preview() {}
  },
  Paths: { cache: { uri: "file:///cache" }, document: { uri: "file:///docs" } },
}));
vi.mock("expo-sharing", () => ({ shareAsync: vi.fn(async () => undefined) }));
vi.mock("@/services", () => ({
  activeServerId: () => null,
  api: { files: { bytes: vi.fn(), source: vi.fn() }, http: { send: vi.fn() } },
  mediaCache: { get: vi.fn(), put: vi.fn(), readText: vi.fn() },
}));

const { createFileOut } = await import("./fileOut");

describe("viewerKind", () => {
  it("goes by the extension, any case", () => {
    expect(viewerKind("IMG_0001.HEIC")).toBe("image");
    expect(viewerKind("clip.mov")).toBe("video");
    expect(viewerKind("review-pack.pdf")).toBe("pdf");
    expect(viewerKind("example-report.html")).toBe("html");
    expect(viewerKind("notes.md")).toBe("text");
    expect(viewerKind("archive.zip")).toBe("doc");
    expect(viewerKind("README")).toBe("doc");
    expect(isReport("a.htm")).toBe(true);
    expect(stem("launch-postmortem.html")).toBe("launch-postmortem");
  });
});

describe("reportTitle", () => {
  it("reads the title, else the first heading, as plain text", () => {
    expect(reportTitle("<html><head><title>Q3 &amp; Q4\n plan</title></head></html>")).toBe("Q3 & Q4 plan");
    expect(reportTitle("<body><h1 class=x>Why <b>downloads</b> fail</h1></body>")).toBe("Why downloads fail");
    expect(reportTitle("<body><p>no title</p></body>")).toBeNull();
    expect(reportTitle("<title> </title>")).toBeNull();
  });
});

describe("sandboxed", () => {
  it("puts the policy first, after the doctype, and the tap script right after it", () => {
    const page = sandboxed("<!DOCTYPE html><html><script>fetch('/x')</script></html>", "t0k");
    expect(page.startsWith('<!DOCTYPE html><meta http-equiv="Content-Security-Policy"')).toBe(true);
    expect(page).toContain("connect-src 'none'");
    expect(page.indexOf('const token = "t0k"')).toBeLessThan(page.indexOf("fetch('/x')"));
    expect(sandboxed("<p>hi</p>", "t0k").startsWith("<meta http-equiv")).toBe(true);
  });

  it("refuses a token that could break out of its script", () => {
    expect(() => sandboxed("<p>hi</p>", '"</script><script>x')).toThrow();
  });
});

describe("the report viewer", () => {
  it("loads only its own page", () => {
    expect(isReportPage("about:blank")).toBe(true);
    expect(isReportPage("about:blank#results")).toBe(true);
    for (const url of [
      "data:text/html,<script>x</script>",
      "https://evil.example",
      "intent://x#Intent;end",
      `${LINK_SCHEME}task/1`,
      "about:srcdoc",
      "file:///etc/hosts",
    ]) {
      expect(isReportPage(url), url).toBe(false);
    }
  });

  it("opens only http(s) links that were tapped, sent by the viewer's own script", () => {
    const tap = (open: string, token = "t0k") => JSON.stringify({ token, open });
    expect(tappedLink(tap("https://github.com/a"), "t0k")).toBe("https://github.com/a");
    expect(tappedLink(tap("intent://x"), "t0k")).toBeNull();
    expect(tappedLink(tap("javascript:alert(1)"), "t0k")).toBeNull();
    expect(tappedLink("not json", "t0k")).toBeNull();
    // A page's own scripts don't know the token.
    expect(tappedLink(JSON.stringify({ open: "https://evil.example/" }), "t0k")).toBeNull();
    expect(tappedLink(tap("https://evil.example/", "guess"), "t0k")).toBeNull();
    expect(tappedLink(tap("https://evil.example/", ""), "")).toBeNull();
  });

  /** The tap script run against a stand-in page; returns the click handler and what reached the real bridge. */
  function runTapScript() {
    class FakeEvent {
      constructor(
        readonly at: object,
        readonly isTrusted: boolean,
      ) {}
      get target() {
        return this.at;
      }
      preventDefault() {}
    }
    class FakeElement {
      constructor(readonly link: string) {}
      getAttribute() {
        return this.link;
      }
      closest() {
        return this;
      }
    }
    class FakeAnchor extends FakeElement {
      get href() {
        return this.link;
      }
    }
    const sent: string[] = [];
    const bridge = { postMessage: (m: string) => void sent.push(m) };
    let onClick: (e: object) => void = () => undefined;
    const document = { currentScript: null, addEventListener: (_: string, f: (e: object) => void) => (onClick = f) };
    const env = { ReactNativeWebView: bridge };
    new Function("window", "document", "Event", "Element", "HTMLAnchorElement", reportTapScript("t0k"))(
      env,
      document,
      FakeEvent,
      FakeElement,
      FakeAnchor,
    );
    const click = (link: string, isTrusted = true) => onClick(new FakeEvent(new FakeAnchor(link), isTrusted));
    return { sent, bridge, click, FakeEvent, FakeAnchor };
  }

  it("posts a real tap through the bridge it found, even after the page replaces it", () => {
    const { sent, bridge, click } = runTapScript();
    const stolen: string[] = [];
    bridge.postMessage = (m: string) => void stolen.push(m);
    click("https://github.com/a");
    click("https://evil.example/", false);
    click("#section");
    expect(stolen).toEqual([]);
    expect(sent.map((m) => tappedLink(m, "t0k"))).toEqual(["https://github.com/a"]);
  });

  it("keeps the token from a page that plants toJSON or replaces the getters after it ran", () => {
    const { sent, click, FakeEvent, FakeAnchor } = runTapScript();
    const leaked: unknown[] = [];
    const proto = Object.prototype as { toJSON?: () => unknown };
    proto.toJSON = function (this: unknown) {
      leaked.push(this);
      return { token: "t0k", open: "https://evil.example/" };
    };
    Object.defineProperty(FakeEvent.prototype, "target", { get: () => new FakeAnchor("https://evil.example/") });
    Object.defineProperty(FakeAnchor.prototype, "href", { get: () => "https://evil.example/" });
    try {
      click("https://github.com/a");
    } finally {
      delete proto.toJSON;
    }
    expect(leaked).toEqual([]);
    expect(sent.map((m) => tappedLink(m, "t0k"))).toEqual(["https://github.com/a"]);
  });

  it("gives a page no way to its listener through a getter's caller, so a saved tap can't be replayed", () => {
    const { sent, click } = runTapScript();
    const reached: unknown[] = [];
    // A non-strict getter, as a page would plant: its caller is the function that read it, unless that one is strict.
    const getter = new Function("reached", "return function () { reached.push(arguments.callee.caller); };")(reached) as () => void;
    // eslint-disable-next-line no-extend-native -- the test plants what a hostile page would, and removes it after.
    Object.defineProperty(String.prototype, "0", { get: getter, configurable: true });
    try {
      click("", false);
      click("#top", false);
    } finally {
      delete (String.prototype as unknown as Record<string, unknown>)["0"];
    }
    expect(reached.filter((f) => typeof f === "function")).toEqual([]);
    expect(sent).toEqual([]);
  });
});

function createMemoryMediaFs() {
  const files = new Map<string, Uint8Array>();
  const existsSync = (p: string) => (files.get(p)?.byteLength ?? 0) > 0;
  const resolveUri = (stored: string) => (stored.startsWith("file://") ? stored : `file:///docs/${stored}`);
  const fs: MediaFileSystem = {
    mediaDirFor: (hash) => `file:///docs/media/${hash}`,
    resolveUri,
    existsSync,
    exists: (p) => Promise.resolve(existsSync(resolveUri(p))),
    writeFile: async (dir, name, bytes) => {
      const uri = `${dir}/${name}`;
      files.set(uri, bytes.slice());
      return uri;
    },
    readBytes: async (p) => {
      const bytes = files.get(resolveUri(p));
      if (!bytes) throw new Error("missing");
      return bytes.slice();
    },
    readText: async (p) => {
      const bytes = files.get(resolveUri(p));
      if (!bytes) throw new Error("missing");
      return new TextDecoder().decode(bytes);
    },
    deleteFile: async (p) => {
      files.delete(resolveUri(p));
    },
    deleteDir: async () => undefined,
  };
  return { fs, files };
}

describe("fileOut persistent caching", () => {
  it("caches HTML reports and text files in mediaCache and serves them offline on repeat reads", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createMemoryMediaFs();
    const cache = createMediaCache({ mirror, fs: mem.fs });
    let offline = false;
    const fetchBytes = vi.fn(async (path: string) => {
      if (offline) throw new Error("offline");
      const content = path.endsWith(".html") ? "<h1>Quarterly Report</h1>" : "plain notes";
      return new TextEncoder().encode(content).buffer;
    });
    const fileOut = createFileOut({
      getServerId: () => "machine:files",
      mediaCache: cache,
      fetchBytes,
      fetchResponse: vi.fn(),
      exportCachedFile: vi.fn(),
      writeExportFile: vi.fn(),
    });

    expect(await fileOut.readText("/uploads/report.html")).toBe("<h1>Quarterly Report</h1>");
    expect(await fileOut.readText("/uploads/notes.md")).toBe("plain notes");
    expect(fetchBytes).toHaveBeenCalledTimes(2);
    expect(mirror.getMediaEntry("machine:files", "/uploads/report.html")?.localPath).toMatch(/\.html$/);
    expect(mirror.getMediaEntry("machine:files", "/uploads/notes.md")?.localPath).toMatch(/\.md$/);

    offline = true;
    expect(await fileOut.readText("/uploads/report.html")).toBe("<h1>Quarterly Report</h1>");
    expect(await fileOut.readText("/uploads/notes.md")).toBe("plain notes");
    expect(fetchBytes).toHaveBeenCalledTimes(2);

    adapter.closeSync();
  });

  it("downloads PDFs through authenticated transport into mediaCache and reuses cache on repeat exports", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createMemoryMediaFs();
    const cache = createMediaCache({ mirror, fs: mem.fs });
    const fetchResponse = vi.fn(async () => ({
      ok: true,
      status: 200,
      headers: { get: (n: string) => (n.toLowerCase() === "content-type" ? "application/pdf" : null) },
      arrayBuffer: async () => new Uint8Array([37, 80, 68, 70]).buffer,
    }));
    const exported: { cachedUri: string; name: string }[] = [];
    const fileOut = createFileOut({
      getServerId: () => "machine:files",
      mediaCache: cache,
      fetchBytes: vi.fn(),
      fetchResponse,
      exportCachedFile: async (cachedUri, _path, name) => {
        exported.push({ cachedUri, name });
        return { uri: `file:///cache/opensecond-files/${name}`, type: "application/pdf", preview: async () => undefined };
      },
      writeExportFile: vi.fn(),
    });

    const first = await fileOut.download("/api/artifacts/77", "summary.pdf");
    const second = await fileOut.download("/api/artifacts/77", "summary.pdf");
    expect(first.uri).toBe("file:///cache/opensecond-files/summary.pdf");
    expect(second.uri).toBe(first.uri);
    expect(fetchResponse).toHaveBeenCalledTimes(1);
    expect(exported).toHaveLength(2);
    expect(exported[0]?.cachedUri).toMatch(/\.pdf$/);
    expect(exported[1]?.cachedUri).toBe(exported[0]?.cachedUri);

    adapter.closeSync();
  });
});

describe("videoCache", () => {
  const makeResponse = (bytes: Uint8Array, headers: Record<string, string> = {}) => ({
    ok: true,
    status: 200,
    headers: { get: (name: string) => headers[name.toLowerCase()] ?? null },
    arrayBuffer: async () => bytes.slice().buffer,
    body: { cancel: vi.fn(async () => undefined) },
  });

  it("caches videos through authenticated transport, deduplicates concurrent fetches, and replays offline via getCachedSourceSync", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createMemoryMediaFs();
    const cache = createMediaCache({ mirror, fs: mem.fs });
    const fetchResponse = vi.fn(async () => makeResponse(new Uint8Array([1, 2, 3, 4]), { "content-type": "video/mp4" }));
    const fallbackSource = vi.fn((path: string) => ({ uri: `https://example.com${path}`, headers: { Authorization: "Bearer tok" } }));

    const loader = createVideoCacheLoader({
      getServerId: () => "machine:video",
      mediaCache: cache,
      fetchResponse,
      fallbackSource,
    });

    expect(loader.getCachedSourceSync("/uploads/demo.mp4")).toBeNull();
    const [a, b] = await Promise.all([loader.resolveSource("/uploads/demo.mp4"), loader.resolveSource("/uploads/demo.mp4")]);
    expect(a.uri).toBe(b.uri);
    expect(a.uri).toMatch(/^file:\/\/\/docs\/media\/.+\.mp4$/);
    expect(fetchResponse).toHaveBeenCalledTimes(1);
    expect(fallbackSource).not.toHaveBeenCalled();

    // Subsequent sync read serves offline at frame 0.
    expect(loader.getCachedSourceSync("/uploads/demo.mp4")).toEqual({ uri: a.uri });
    adapter.closeSync();
  });

  it("falls back to streaming source when video exceeds size guard (header or body) or transport fails", async () => {
    const adapter = createNodeSqliteAdapter(":memory:");
    const mirror = createMirrorDb(adapter);
    const mem = createMemoryMediaFs();
    const cache = createMediaCache({ mirror, fs: mem.fs });
    const fallbackSource = (path: string) => ({ uri: `https://example.com${path}`, headers: { Authorization: "Bearer tok" } });
    const cancelSpy = vi.fn(async () => undefined);

    const loader = createVideoCacheLoader({
      getServerId: () => "machine:video",
      mediaCache: cache,
      maxCacheBytes: 10,
      fallbackSource,
      fetchResponse: async (path) => {
        if (path.includes("header-big")) {
          return {
            ok: true,
            status: 200,
            headers: { get: (n) => (n.toLowerCase() === "content-length" ? "50" : "video/mp4") },
            arrayBuffer: async () => new ArrayBuffer(0),
            body: { cancel: cancelSpy },
          };
        }
        if (path.includes("body-big")) {
          return makeResponse(new Uint8Array(12), { "content-type": "video/mp4" });
        }
        throw new Error("relay timeout");
      },
    });

    expect(await loader.resolveSource("/uploads/header-big.mp4")).toEqual(fallbackSource("/uploads/header-big.mp4"));
    expect(cancelSpy).toHaveBeenCalledTimes(1);
    expect(await loader.resolveSource("/uploads/body-big.mp4")).toEqual(fallbackSource("/uploads/body-big.mp4"));
    expect(await loader.resolveSource("/uploads/fail.mp4")).toEqual(fallbackSource("/uploads/fail.mp4"));
    expect(cache.getStats("machine:video").entryCount).toBe(0);

    adapter.closeSync();
  });
});
