import { createRequire } from "node:module";
import type { ReactElement, ReactNode } from "react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createMirrorDb } from "@/mirror";
import { createNodeSqliteAdapter } from "@/mirror/nodeSqliteAdapter";
import { createMediaCache, type MediaFileSystem } from "./mediaCache";
import { CHAT_THUMB_WIDTH_SINGLE, createServerImageLoader, withThumbWidth, type ServerImageLoader } from "./serverImageLoader";

const { renderToStaticMarkup } = createRequire(import.meta.url)("react-dom/server") as {
  renderToStaticMarkup: (element: ReactElement) => string;
};

const captured = vi.hoisted(() => ({
  views: [] as Record<string, unknown>[],
  images: [] as Record<string, unknown>[],
  spinners: 0,
  icons: [] as string[],
  loader: undefined as ServerImageLoader | undefined,
  useCustomHooks: false,
  hookSlots: [] as unknown[],
  hookCursor: 0,
  effects: [] as { fn: () => void | (() => void); deps: unknown[] }[],
  effectIndex: 0,
  prevEffectDeps: [] as (unknown[] | undefined)[],
}));

vi.mock("react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("react")>();
  return {
    ...actual,
    useState: (initial: unknown) => {
      if (!captured.useCustomHooks) return actual.useState(initial);
      const idx = captured.hookCursor++;
      if (!(idx in captured.hookSlots)) {
        captured.hookSlots[idx] = typeof initial === "function" ? (initial as () => unknown)() : initial;
      }
      const setState = (next: unknown) => {
        captured.hookSlots[idx] = typeof next === "function" ? (next as (prev: unknown) => unknown)(captured.hookSlots[idx]) : next;
      };
      return [captured.hookSlots[idx], setState];
    },
    useMemo: (fn: () => unknown, deps: unknown[]) => {
      if (!captured.useCustomHooks) return actual.useMemo(fn, deps);
      return fn();
    },
    useEffect: (fn: () => void | (() => void), deps: unknown[]) => {
      if (!captured.useCustomHooks) return actual.useEffect(fn, deps);
      const idx = captured.effectIndex++;
      const prev = captured.prevEffectDeps[idx];
      const changed = !prev || prev.length !== deps.length || deps.some((d, i) => !Object.is(d, prev[i]));
      if (changed) {
        captured.prevEffectDeps[idx] = deps;
        captured.effects.push({ fn, deps });
      }
    },
  };
});

vi.mock("react-native", () => ({
  StyleSheet: { create: <T,>(s: T) => s, absoluteFill: { position: "absolute", left: 0, right: 0, top: 0, bottom: 0 } },
  View: ({ children, style, ...rest }: { children?: ReactNode; style?: unknown } & Record<string, unknown>) => {
    captured.views.push({ style, ...rest });
    return <div>{children}</div>;
  },
  Image: (props: Record<string, unknown>) => {
    captured.images.push(props);
    return <img data-testid={props.testID as string | undefined} src={(props.source as { uri?: string } | undefined)?.uri} alt="" />;
  },
  ActivityIndicator: () => {
    captured.spinners += 1;
    return <i data-spinner="true" />;
  },
}));
vi.mock("@/api", () => ({ isServerPath: (p: string) => p.startsWith("/") }));
vi.mock("@/services", () => ({
  api: { files: { source: (p: string) => ({ uri: `https://example.com${p}` }) } },
  get serverImageLoader() {
    return captured.loader;
  },
}));
vi.mock("@/theme", () => ({ useTheme: () => ({ colors: { surfaceRaised: "#222222", textTertiary: "#888888" } }) }));
vi.mock("@/ui", () => ({
  Icon: ({ name }: { name: string }) => {
    captured.icons.push(name);
    return <i data-icon={name} />;
  },
}));

const { ServerImage } = await import("./ServerImage");

// Valid opaque 1x1 ThumbHash bytes encoded in base64 (constant mid-grey, landscape 7:4)
const SAMPLE_THUMBHASH = Buffer.from([
  0x20, 0x08, 0x20, 0x04, 0x80, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88, 0x88,
  0x88, 0x88, 0x88, 0x88, 0x88,
]).toString("base64");

function resetCapture() {
  captured.views = [];
  captured.images = [];
  captured.spinners = 0;
  captured.icons = [];
}

function createDiskBackedLoader(fetchResponse: Parameters<typeof createServerImageLoader>[0]["fetchResponse"]) {
  const adapter = createNodeSqliteAdapter(":memory:");
  const mirror = createMirrorDb(adapter);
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
    deleteFile: async (p) => {
      files.delete(resolveUri(p));
    },
    deleteDir: async () => undefined,
  };
  const cache = createMediaCache({ mirror, fs });
  const loader = createServerImageLoader({
    fetchResponse,
    diskCache: cache.asDiskCache(() => "machine:img"),
  });
  return { adapter, cache, loader, files };
}

describe("ServerImage frame-0 placeholders and aspect ratio", () => {
  beforeEach(() => {
    resetCapture();
    captured.loader = undefined;
    captured.useCustomHooks = false;
    captured.hookSlots = [];
    captured.hookCursor = 0;
    captured.effects = [];
    captured.effectIndex = 0;
    captured.prevEffectDeps = [];
  });

  it("reserves exact aspectRatio from width/height and renders blurred ThumbHash placeholder instead of spinner", () => {
    const html = renderToStaticMarkup(
      <ServerImage path="/uploads/photo.webp" thumbWidth={480} width={1600} height={900} thumbhash={SAMPLE_THUMBHASH} />,
    );
    expect(html).toContain('data-testid="server-image-placeholder"');
    expect(captured.spinners).toBe(0);
    expect(captured.images).toHaveLength(2);
    expect(captured.images[0]).toMatchObject({ testID: "server-image-placeholder", blurRadius: 2 });
    const frameStyles = captured.views[0]!.style as (Record<string, unknown> | undefined)[];
    expect(frameStyles).toContainEqual({ aspectRatio: 1600 / 900 });
  });

  it("falls back to ThumbHash header aspectRatio when width and height are omitted", () => {
    renderToStaticMarkup(<ServerImage path="/uploads/photo.webp" thumbhash={SAMPLE_THUMBHASH} />);
    const frameStyles = captured.views[0]!.style as (Record<string, unknown> | undefined)[];
    expect(frameStyles.some((s) => s && typeof s.aspectRatio === "number" && Math.abs(s.aspectRatio - 7 / 4) < 0.01)).toBe(true);
  });

  it("shows ActivityIndicator when no ThumbHash is available", () => {
    const html = renderToStaticMarkup(<ServerImage path="/uploads/plain.png" />);
    expect(html).not.toContain("server-image-placeholder");
    expect(captured.images).toHaveLength(1);
    expect(captured.spinners).toBe(1);
  });

  it("renders cached disk images synchronously at frame 0 after clearMemoryCache with zero spinners", async () => {
    const fetchResponse = vi.fn();
    const { adapter, cache, loader } = createDiskBackedLoader(fetchResponse);
    const thumbReq = withThumbWidth("/uploads/cold.png", CHAT_THUMB_WIDTH_SINGLE, "webp");
    const cachedUri = await cache.put("machine:img", thumbReq, new Uint8Array([1, 2, 3, 4]), { contentType: "image/webp" });
    loader.clearMemoryCache();
    captured.loader = loader;

    renderToStaticMarkup(<ServerImage path="/uploads/cold.png" thumbWidth={CHAT_THUMB_WIDTH_SINGLE} />);
    expect(captured.spinners).toBe(0);
    expect(captured.images).toHaveLength(1);
    expect(captured.images[0]?.source).toEqual({ uri: cachedUri });
    expect(fetchResponse).not.toHaveBeenCalled();

    adapter.closeSync();
  });

  it("shows cached w=480 fallback thumbnail under progressive fullscreen view with zero spinner flash", async () => {
    const fetchResponse = vi.fn(async () => ({
      ok: true,
      status: 200,
      headers: { get: () => "image/png" },
      arrayBuffer: async () => new Uint8Array([1, 2, 3]).buffer,
    }));
    const { adapter, cache, loader } = createDiskBackedLoader(fetchResponse);
    const thumbReq = withThumbWidth("/uploads/full.png", CHAT_THUMB_WIDTH_SINGLE, "webp");
    const thumbUri = await cache.put("machine:img", thumbReq, new Uint8Array([9, 8, 7]), { contentType: "image/webp" });
    loader.clearMemoryCache();
    captured.loader = loader;

    const html = renderToStaticMarkup(<ServerImage path="/uploads/full.png" />);
    expect(html).toContain('data-testid="server-image-fallback-thumb"');
    expect(captured.spinners).toBe(0);
    expect(captured.images[0]).toMatchObject({ testID: "server-image-fallback-thumb", source: { uri: thumbUri } });
    expect(captured.images[0]?.blurRadius).toBeUndefined();

    adapter.closeSync();
  });

  it("invalidates stale local file:// entries once on onError, refetches from network, and stops retrying on second error", async () => {
    let fetchCount = 0;
    const { adapter, cache, loader } = createDiskBackedLoader(async () => {
      fetchCount += 1;
      return {
        ok: true,
        status: 200,
        headers: { get: () => "image/webp" },
        arrayBuffer: async () => new Uint8Array([fetchCount, 2, 3, 4]).buffer,
      };
    });
    const thumbReq = withThumbWidth("/uploads/heal.png", CHAT_THUMB_WIDTH_SINGLE, "webp");
    const staleUri = await cache.put("machine:img", thumbReq, new Uint8Array([0, 0, 0]), { contentType: "image/webp" });
    loader.clearMemoryCache();
    captured.loader = loader;
    captured.useCustomHooks = true;

    const render = () => {
      resetCapture();
      captured.hookCursor = 0;
      captured.effectIndex = 0;
      captured.effects = [];
      renderToStaticMarkup(<ServerImage path="/uploads/heal.png" thumbWidth={CHAT_THUMB_WIDTH_SINGLE} />);
    };
    const flushEffects = async () => {
      for (const eff of captured.effects) eff.fn();
      await new Promise((resolve) => setTimeout(resolve, 10));
    };

    // Frame 0 renders stale cached local URI.
    render();
    expect(captured.images[0]?.source).toEqual({ uri: staleUri });
    expect(fetchCount).toBe(0);

    // Local image error invalidates cache and triggers exactly one network refetch.
    (captured.images[0]!.onError as () => void)();
    render();
    await flushEffects();
    expect(fetchCount).toBe(1);

    // Re-render displays the refreshed URI.
    render();
    expect(captured.images[0]?.source).toEqual({ uri: staleUri });
    expect(captured.icons).toEqual([]);

    // Second error shows failure icon instead of looping another refetch.
    (captured.images[0]!.onError as () => void)();
    render();
    await flushEffects();
    expect(fetchCount).toBe(1);
    expect(captured.icons).toEqual(["image-outline"]);

    adapter.closeSync();
  });
});
