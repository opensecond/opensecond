import type { BrowserInfo, BrowserInput, BrowserSession } from "@opensecond/api-types";
import {
  HOST_HTTP_TOKEN,
  ManifestValidationError,
  createClientKernel,
  validateClientManifest,
  type HostHttpClient,
  type HostHttpOptions,
} from "@opensecond/client-kernel";
import { describe, expect, it, vi } from "vitest";
import {
  BROWSER_CONTROL_MODE,
  BROWSER_OWNER_CONTROL,
  BROWSER_PLUGIN_ID,
  BROWSER_ROUTE_ID,
  BROWSER_VIEW_MODE,
  browserFramePath,
  createBrowserClient,
  createBrowserExtension,
  createBrowserManifest,
  createBrowserSessionStore,
  extractBrowserEventDevice,
  extractBrowserSiteLabel,
  formatBrowserSessionMode,
  formatBrowserStatus,
  getActiveBrowserTab,
  isBrowserControlledByDevice,
  isBrowserHandoffUnclaimed,
  isBrowserSessionAvailable,
  isBrowserSessionInteractive,
  isBrowserWaitingOnOwner,
} from "./index";

function makeSession(overrides?: Partial<BrowserSession>): BrowserSession {
  return {
    mode: BROWSER_VIEW_MODE,
    password: "secret",
    user: "viewer",
    url: "https://browser.example/vnc",
    screen: { width: 1280, height: 720 },
    ...overrides,
  };
}

function makeMockHttp() {
  const get = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const post = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const put = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const patch = vi.fn<(path: string, body?: unknown, options?: HostHttpOptions) => Promise<unknown>>();
  const del = vi.fn<(path: string, options?: HostHttpOptions) => Promise<unknown>>();
  const http: HostHttpClient = {
    get: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? get(path) : get(path, options)) as Promise<T>,
    post: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? post(path, body) : post(path, body, options)) as Promise<T>,
    put: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? put(path, body) : put(path, body, options)) as Promise<T>,
    patch: <T>(path: string, body?: unknown, options?: HostHttpOptions) =>
      (options === undefined ? patch(path, body) : patch(path, body, options)) as Promise<T>,
    delete: <T>(path: string, options?: HostHttpOptions) => (options === undefined ? del(path) : del(path, options)) as Promise<T>,
  };
  return { http, get, post, put, patch, del };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason?: unknown) => void;
  const promise = new Promise<T>((res, rej) => {
    resolve = res;
    reject = rej;
  });
  return { promise, resolve, reject };
}

async function flushMicrotasks(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

describe("manifest", () => {
  it("produces a valid default Browser manifest and merges overrides without mutating defaults", () => {
    const manifest = createBrowserManifest();
    expect(manifest).toEqual({
      id: "browser",
      name: "Browser",
      version: "0.1.0",
      description: "Live remote browser viewing and interactive handoff controls.",
      capabilities: ["ui_slots", "lifecycle", "services", "events", "routes"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createBrowserManifest({
      platforms: ["mobile"],
      capabilities: ["ui_slots", "events", "events", "routes"],
      routes: [{ routeId: BROWSER_ROUTE_ID, title: "Browser", presentation: "screen" }],
      defaultEnabled: false,
      serverManaged: true,
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "events", "routes"]);
    expect(customized.platforms).toEqual(["mobile"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(createBrowserManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events", "routes"]);

    expect(() =>
      createBrowserManifest({
        capabilities: ["lifecycle"],
        routes: [{ routeId: BROWSER_ROUTE_ID, title: "Browser" }],
      }),
    ).toThrow(ManifestValidationError);
  });
});

describe("api", () => {
  it("calls session, input, and framePath with expected paths, queries, bodies, and signals", async () => {
    const session = makeSession({ mode: BROWSER_CONTROL_MODE });
    const info: BrowserInfo = { control: BROWSER_OWNER_CONTROL, device: "phone-1" };
    const input: BrowserInput = { kind: "takeover", device: "phone-1" };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(session);
    post.mockResolvedValueOnce(info);

    const client = createBrowserClient(http);
    const controller = new AbortController();

    await expect(client.session("phone-1")).resolves.toEqual(session);
    await expect(client.session("phone-1", controller.signal)).resolves.toEqual(session);
    await expect(client.input(input)).resolves.toEqual(info);
    expect(client.framePath(123456)).toBe("/api/browser/frame.jpg?t=123456");
    expect(browserFramePath(99)).toBe("/api/browser/frame.jpg?t=99");

    expect(get).toHaveBeenNthCalledWith(1, "/api/browser/session", { query: { device: "phone-1" } });
    expect(get).toHaveBeenNthCalledWith(2, "/api/browser/session", { query: { device: "phone-1" }, signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/browser/input", input);
  });
});

describe("model", () => {
  it("evaluates control ownership, session modes, status badges, active tabs, site labels, and event device extraction", () => {
    expect(isBrowserHandoffUnclaimed({ control: BROWSER_OWNER_CONTROL, device: "" })).toBe(true);
    expect(isBrowserHandoffUnclaimed({ control: BROWSER_OWNER_CONTROL, device: "dev-1" })).toBe(false);

    expect(isBrowserControlledByDevice({ control: BROWSER_OWNER_CONTROL, device: "dev-1" }, "dev-1")).toBe(true);
    expect(isBrowserControlledByDevice({ control: BROWSER_OWNER_CONTROL, device: null }, "dev-1")).toBe(true);
    expect(isBrowserControlledByDevice({ control: BROWSER_OWNER_CONTROL, device: "dev-2" }, "dev-1")).toBe(false);

    expect(isBrowserWaitingOnOwner({ control: BROWSER_OWNER_CONTROL, device: "" }, "dev-1")).toBe(true);
    expect(isBrowserWaitingOnOwner({ control: BROWSER_OWNER_CONTROL, device: "dev-1", handoff: "Sign in" }, "dev-1")).toBe(true);
    expect(isBrowserWaitingOnOwner({ control: BROWSER_OWNER_CONTROL, device: "dev-1", handoff: null }, "dev-1")).toBe(false);

    expect(isBrowserSessionAvailable(makeSession())).toBe(true);
    expect(isBrowserSessionAvailable(makeSession({ url: "   " }))).toBe(false);
    expect(isBrowserSessionAvailable(null)).toBe(false);

    expect(isBrowserSessionInteractive(makeSession({ mode: BROWSER_CONTROL_MODE }))).toBe(true);
    expect(isBrowserSessionInteractive(makeSession({ mode: BROWSER_VIEW_MODE }))).toBe(false);
    expect(isBrowserSessionInteractive(makeSession({ mode: BROWSER_CONTROL_MODE, url: null }))).toBe(false);

    expect(formatBrowserSessionMode(null)).toBe("Unavailable");
    expect(formatBrowserSessionMode(makeSession({ mode: BROWSER_CONTROL_MODE }))).toBe("Interactive control");
    expect(formatBrowserSessionMode(makeSession({ mode: BROWSER_VIEW_MODE }))).toBe("View only");
    expect(formatBrowserSessionMode(makeSession({ mode: "observer" }))).toBe("observer");
    expect(formatBrowserSessionMode(makeSession({ mode: "  " }))).toBe("View only");

    expect(formatBrowserStatus({ control: BROWSER_OWNER_CONTROL, device: "" }, "dev-1")).toEqual({
      text: "Paused · waiting on you",
      tone: "waiting",
    });
    expect(formatBrowserStatus({ control: BROWSER_OWNER_CONTROL, device: "dev-1" }, "dev-1")).toEqual({
      text: "You're driving",
      tone: "you",
    });
    expect(formatBrowserStatus({ control: BROWSER_OWNER_CONTROL, device: "dev-2" }, "dev-1")).toEqual({
      text: "Driving on your other device",
      tone: "you",
    });
    expect(formatBrowserStatus({ control: "agent", driver: null }, "dev-1")).toEqual({ text: "Watching", tone: "idle" });
    expect(formatBrowserStatus({ control: "agent", driver: "OpenSecond" }, "dev-1")).toEqual({
      text: "OpenSecond is driving",
      tone: "agent",
    });
    expect(formatBrowserStatus({ control: "agent", driver: "Worker" }, "dev-1")).toEqual({
      text: "Worker is driving",
      tone: "agent",
    });

    const activeTab = { id: 2, active: true, title: "Docs", url: "https://www.opensecond.ai/docs" };
    expect(getActiveBrowserTab({ tabs: [{ id: 1, active: false }, activeTab] })).toEqual(activeTab);
    expect(extractBrowserSiteLabel({ tabs: [activeTab] })).toBe("opensecond.ai");
    expect(extractBrowserSiteLabel({ url: "about:blank" })).toBe("New tab");
    expect(extractBrowserSiteLabel({ url: "" })).toBe("New tab");
    expect(extractBrowserSiteLabel({ tabs: [{ id: 3, active: true, title: "Settings", url: "chrome://settings" }] })).toBe("Settings");
    expect(extractBrowserSiteLabel({ url: "chrome://version" })).toBe("chrome://version");

    expect(extractBrowserEventDevice({ topic: "browser_changed", payload: { device: " phone-1 " } })).toBe("phone-1");
    expect(extractBrowserEventDevice({ topic: "browser_changed", payload: { device: "   " } })).toBeUndefined();
    expect(extractBrowserEventDevice({ topic: "browser_changed", payload: { device: 42 } })).toBeUndefined();
    expect(extractBrowserEventDevice({ topic: "browser_changed", payload: ["phone-1"] })).toBeUndefined();
    expect(extractBrowserEventDevice({ topic: "browser_changed", payload: null })).toBeUndefined();
    expect(extractBrowserEventDevice({ topic: "browser_changed" })).toBeUndefined();
  });
});

describe("store", () => {
  it("deduplicates concurrent refreshes per device while allowing parallel devices and keeping idle snapshots stable", async () => {
    const dev1 = deferred<BrowserSession>();
    const dev2 = deferred<BrowserSession>();
    const { http, get } = makeMockHttp();
    get.mockImplementation((_path, options) => (options?.query?.device === "dev-1" ? dev1.promise : dev2.promise));

    const store = createBrowserSessionStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    const idleA = store.getSnapshot("dev-1");
    const idleB = store.getSnapshot("dev-1");
    expect(idleA).toBe(idleB);
    expect(idleA).toEqual({ device: "dev-1", session: null, loading: false, error: null });
    expect(store.shouldFetch("dev-1", http)).toBe(true);

    const p1a = store.refresh("dev-1");
    const p1b = store.refresh("dev-1", http);
    const p2 = store.refresh("dev-2");
    expect(p1a).toBe(p1b);
    expect(p2).not.toBe(p1a);
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.shouldFetch("dev-1", http)).toBe(false);

    const s1 = makeSession({ mode: BROWSER_CONTROL_MODE });
    const s2 = makeSession({ mode: BROWSER_VIEW_MODE });
    dev1.resolve(s1);
    dev2.resolve(s2);

    await expect(p1a).resolves.toEqual(s1);
    await expect(p2).resolves.toEqual(s2);
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: s1, loading: false, error: null });
    expect(store.getSnapshot("dev-2")).toEqual({ device: "dev-2", session: s2, loading: false, error: null });
    expect(store.getLoadedDevices()).toEqual(["dev-1", "dev-2"]);
    expect(store.shouldFetch("dev-1", http)).toBe(false);
    unsub();
  });

  it("returns current session without fetching when no HTTP client is available", async () => {
    const store = createBrowserSessionStore();
    await expect(store.refresh("dev-1")).resolves.toBeNull();
    const seeded = makeSession();
    store.setSession("dev-1", seeded);
    await expect(store.refresh("dev-1")).resolves.toEqual(seeded);
  });

  it("ignores stale responses after switching HTTP clients or calling setSession", async () => {
    const clientADeferred = deferred<BrowserSession>();
    const clientBDeferred = deferred<BrowserSession>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createBrowserSessionStore();
    const listener = vi.fn();
    store.subscribe(listener);

    const refreshA = store.refresh("dev-1", clientA.http);
    expect(store.shouldFetch("dev-1", clientB.http)).toBe(true);
    const refreshB = store.refresh("dev-1", clientB.http);

    const manual = makeSession({ mode: BROWSER_CONTROL_MODE, user: "manual" });
    store.setSession("dev-1", manual);
    const callsAfterManual = listener.mock.calls.length;
    store.setSession("dev-1", manual);
    expect(listener).toHaveBeenCalledTimes(callsAfterManual);

    clientBDeferred.resolve(makeSession({ user: "stale-b" }));
    await expect(refreshB).resolves.toBeNull();
    clientADeferred.resolve(makeSession({ user: "stale-a" }));
    await expect(refreshA).resolves.toBeNull();
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: manual, loading: false, error: null });

    store.setSession("dev-1", null);
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: null, loading: false, error: null });
    const callsAfterClear = listener.mock.calls.length;
    store.setSession("dev-1", null);
    store.setSession("never-loaded", null);
    expect(listener).toHaveBeenCalledTimes(callsAfterClear);
  });

  it("records errors for Error rejections, non-Error rejections, and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Unauthorized"))
      .mockRejectedValueOnce("raw")
      .mockImplementationOnce(() => {
        throw new Error("Sync error");
      });

    const store = createBrowserSessionStore(() => http);

    await expect(store.refresh("dev-1")).resolves.toBeNull();
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: null, loading: false, error: "Unauthorized" });

    await expect(store.refresh("dev-1")).resolves.toBeNull();
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: null, loading: false, error: "Failed to load Browser session" });

    await expect(store.refresh("dev-1")).resolves.toBeNull();
    expect(store.getSnapshot("dev-1")).toEqual({ device: "dev-1", session: null, loading: false, error: "Sync error" });
  });

  it("refreshes all loaded devices and invalidates in-flight fetches on reset", async () => {
    const first = deferred<BrowserSession>();
    const second = deferred<BrowserSession>();
    const third = deferred<BrowserSession>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createBrowserSessionStore(() => http);
    const p1 = store.refresh("dev-1");
    store.reset();
    const p2 = store.refresh("dev-1");
    first.resolve(makeSession({ user: "stale-1" }));
    await expect(p1).resolves.toBeNull();
    expect(store.getSnapshot("dev-1").loading).toBe(true);

    store.reset();
    const p3 = store.refresh("dev-1");
    second.reject(new Error("stale fail"));
    await expect(p2).resolves.toBeNull();
    expect(store.getSnapshot("dev-1").loading).toBe(true);

    const s1 = makeSession({ user: "fresh-1" });
    third.resolve(s1);
    await expect(p3).resolves.toEqual(s1);

    const s2 = makeSession({ user: "refreshed-1" });
    get.mockResolvedValueOnce(s2);
    await store.refreshAllLoaded();
    expect(store.getSnapshot("dev-1").session).toEqual(s2);
  });
});

describe("createBrowserExtension kernel integration", () => {
  it("registers slots and Browser route, refreshes targeted and broadcast browser events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const s1 = makeSession({ user: "one" });
    const s2 = makeSession({ user: "two" });
    const s3 = makeSession({ user: "three" });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(s1).mockResolvedValueOnce(s2).mockResolvedValueOnce(s3);

    const events: string[] = [];
    const store = createBrowserSessionStore();
    const slotComponent = { name: "BrowserHeaderAction" };
    const routeComponent = { name: "BrowserScreen" };

    const kernel = createClientKernel({ platform: "mobile" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createBrowserExtension({
      manifest: {
        uiSlots: [{ slot: "chat_header_action", slotId: "browser-live-view", title: "Live browser", priority: 80 }],
        routes: [{ routeId: BROWSER_ROUTE_ID, title: "Browser", presentation: "screen" }],
      },
      store,
      getDevice: () => "default-device",
      slots: [{ slotId: "browser-live-view", loader: () => Promise.resolve({ default: slotComponent }) }],
      routeLoader: () => Promise.resolve({ default: routeComponent }),
      onBoot: () => {
        events.push("boot");
      },
      onForeground: () => {
        events.push("foreground");
      },
      onBackground: () => {
        events.push("background");
      },
      onNetworkChange: (_ctx, event) => {
        events.push(`network:${event.link}`);
      },
      onServerChange: () => {
        events.push(`server_change:${store.getLoadedDevices().length}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getLoadedDevices().length}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);
    expect(await kernel.resolveSlots("chat_header_action")[0]?.loader()).toEqual({ default: slotComponent });
    expect(await kernel.resolveRoute(BROWSER_ROUTE_ID)?.loader()).toEqual({ default: routeComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    await kernel.dispatchLifecycle({ type: "background" });
    await kernel.dispatchLifecycle({ type: "network_change", online: true, link: "cellular" });
    expect(events).toEqual(["boot", "foreground", "background", "network:cellular"]);

    expect(kernel.emitEvent({ pluginId: "cloud-vm", topic: "vm_state_changed" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    // Broadcast event with no loaded devices falls back to getDevice adapter.
    expect(kernel.emitEvent({ pluginId: BROWSER_PLUGIN_ID, topic: "browser_changed" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenNthCalledWith(1, "/api/browser/session", { query: { device: "default-device" } });
    expect(store.getSnapshot("default-device").session).toEqual(s1);

    // Broadcast event with loaded devices refreshes all loaded devices.
    expect(kernel.emitEvent({ pluginId: BROWSER_PLUGIN_ID, topic: "browser_changed" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenNthCalledWith(2, "/api/browser/session", { query: { device: "default-device" } });
    expect(store.getSnapshot("default-device").session).toEqual(s2);

    // Targeted event refreshes only the specified device.
    expect(kernel.emitEvent({ pluginId: BROWSER_PLUGIN_ID, topic: "browser_changed", payload: { device: "tablet-9" } })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenNthCalledWith(3, "/api/browser/session", { query: { device: "tablet-9" } });
    expect(store.getSnapshot("tablet-9").session).toEqual(s3);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getLoadedDevices()).toEqual([]);
    expect(events[4]).toBe("server_change:0");

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(events[5]).toBe("sign_out:0");

    expect(kernel.unregisterPlugin(BROWSER_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("chat_header_action")).toHaveLength(0);
    expect(kernel.resolveRoute(BROWSER_ROUTE_ID)).toBeUndefined();
    expect(kernel.emitEvent({ pluginId: BROWSER_PLUGIN_ID, topic: "browser_changed" })).toBe(0);
  });

  it("uses custom getHttp when provided and cleans up owned store on unregister", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    customHttp.get.mockResolvedValueOnce(makeSession());

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(createBrowserExtension({ getHttp: () => customHttp.http, getDevice: () => "desk-1" }));

    expect(kernel.emitEvent({ pluginId: BROWSER_PLUGIN_ID, topic: "browser_changed" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledWith("/api/browser/session", { query: { device: "desk-1" } });
    expect(kernel.unregisterPlugin(BROWSER_PLUGIN_ID)).toBe(true);
  });
});
