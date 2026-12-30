import { describe, expect, it, vi } from "vitest";
import type { HostHttpClient } from "./host";
import { createClientKernel } from "./registry";
import {
  createRuntimeExtensionClient,
  createRuntimeExtensionPlugin,
  createRuntimeExtensionViewProvider,
  syncRuntimeExtensions,
  type RuntimeExtensionClient,
  type RuntimeExtensionEntry,
  type RuntimeExtensionsPage,
} from "./runtimeExtensions";
import type { ClientSlotKind } from "./manifest";
import type { ExtensionViewDocument } from "./ui";

function makeHttpClient(handlers: {
  get?: (path: string, options?: unknown) => Promise<unknown>;
  post?: (path: string, body?: unknown, options?: unknown) => Promise<unknown>;
}): {
  http: HostHttpClient;
  getMock: ReturnType<typeof vi.fn>;
  postMock: ReturnType<typeof vi.fn>;
} {
  const getMock = vi.fn((path: string, options?: unknown) =>
    handlers.get ? handlers.get(path, options) : Promise.reject(new Error("Unexpected GET")),
  );
  const postMock = vi.fn((path: string, body?: unknown, options?: unknown) =>
    handlers.post ? handlers.post(path, body, options) : Promise.reject(new Error("Unexpected POST")),
  );
  const http: HostHttpClient = {
    get: getMock as HostHttpClient["get"],
    post: postMock as HostHttpClient["post"],
    put: vi.fn(() => Promise.reject(new Error("Unexpected PUT"))),
    patch: vi.fn(() => Promise.reject(new Error("Unexpected PATCH"))),
    delete: vi.fn(() => Promise.reject(new Error("Unexpected DELETE"))),
  };
  return { http, getMock, postMock };
}

function makeRuntimeEntry(overrides: Partial<RuntimeExtensionEntry> = {}): RuntimeExtensionEntry {
  return {
    id: "weather-widget",
    name: "Weather Widget",
    version: "1.0.0",
    description: "Drop-in weather card",
    source: "runtime",
    enabled: true,
    capabilities: ["ui_slots", "unsupported_future_cap"],
    uiSlots: [{ slot: "sidebar_section", slotId: "weather-sidebar", title: "Weather", priority: 25 }],
    hasView: true,
    mcpUrl: null,
    healthStatus: "healthy",
    healthDetail: null,
    ...overrides,
  };
}

function makeValidViewDoc(id = "weather-widget"): ExtensionViewDocument {
  return {
    id,
    title: "Weather",
    nodes: [
      {
        kind: "metric_row",
        id: "temp",
        label: "Temperature",
        value: "22°C",
        tone: "success",
      },
    ],
  };
}

describe("createRuntimeExtensionClient", () => {
  it("calls list, reload, and getView against the runtime endpoints and validates view documents", async () => {
    const page: RuntimeExtensionsPage = {
      directory: "/tmp/runtime-extensions",
      extensions: [makeRuntimeEntry()],
    };
    const validDoc = makeValidViewDoc();
    const { http, getMock, postMock } = makeHttpClient({
      get: (path) => {
        if (path === "/api/plugins/runtime") return Promise.resolve(page);
        if (path === "/api/plugins/runtime/weather%20widget/view") return Promise.resolve(validDoc);
        return Promise.reject(new Error(`Unexpected GET ${path}`));
      },
      post: (path) => {
        if (path === "/api/plugins/runtime/reload") return Promise.resolve(page);
        return Promise.reject(new Error(`Unexpected POST ${path}`));
      },
    });

    const controller = new AbortController();
    const client = createRuntimeExtensionClient(http);

    await expect(client.list(controller.signal)).resolves.toEqual(page);
    await expect(client.reload(controller.signal)).resolves.toEqual(page);
    await expect(client.getView("weather widget", controller.signal)).resolves.toEqual(validDoc);

    expect(getMock).toHaveBeenCalledWith("/api/plugins/runtime", { signal: controller.signal });
    expect(postMock).toHaveBeenCalledWith("/api/plugins/runtime/reload", undefined, { signal: controller.signal });
    expect(getMock).toHaveBeenCalledWith("/api/plugins/runtime/weather%20widget/view", { signal: controller.signal });
  });

  it("rejects invalid ExtensionViewDocument payloads returned by the server", async () => {
    const { http } = makeHttpClient({
      get: () =>
        Promise.resolve({
          id: "bad-ext",
          nodes: [{ kind: "unsupported_widget", id: "boom" }],
        }),
    });

    const client = createRuntimeExtensionClient(http);
    await expect(client.getView("bad-ext")).rejects.toThrow(/unknown node kind "unsupported_widget"/i);
  });

  it("rejects empty extension ids and malformed page envelopes", async () => {
    const { http } = makeHttpClient({
      get: () => Promise.resolve({ directory: 123, extensions: null }),
    });
    const client = createRuntimeExtensionClient(http);

    await expect(client.list()).rejects.toThrow(/invalid runtime extensions response/i);
    await expect(client.getView("   ")).rejects.toThrow(/runtime extension id/i);
  });
});

describe("createRuntimeExtensionViewProvider", () => {
  it("starts with a loading notice, memoizes documents, notifies subscribers on refresh, and falls back safely on error", async () => {
    const validDoc = makeValidViewDoc();
    let shouldFail = false;
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      getView: vi.fn(() => {
        if (shouldFail) return Promise.reject(new Error("Network down"));
        return Promise.resolve(validDoc);
      }),
    };

    const provider = createRuntimeExtensionViewProvider("weather-widget", client, "Weather Widget");
    const listener = vi.fn();
    const unsub = provider.subscribe(listener);

    const initialDoc = provider.getDocument();
    expect(provider.getDocument()).toBe(initialDoc);
    expect(initialDoc.nodes[0]).toMatchObject({ kind: "notice", tone: "neutral" });

    await provider.refresh();
    expect(listener).toHaveBeenCalledTimes(1);
    const refreshedDoc = provider.getDocument();
    expect(refreshedDoc).toBe(validDoc);
    expect(provider.getDocument()).toBe(refreshedDoc);

    shouldFail = true;
    await provider.refresh();
    expect(listener).toHaveBeenCalledTimes(2);
    expect(provider.getDocument().nodes[0]).toMatchObject({
      kind: "notice",
      tone: "danger",
      body: "Network down",
      action: { id: "refresh", label: "Retry" },
    });

    shouldFail = false;
    await provider.onAction?.({ actionId: "refresh" });
    expect(listener).toHaveBeenCalledTimes(3);
    expect(provider.getDocument()).toBe(validDoc);

    provider.reset();
    expect(listener).toHaveBeenCalledTimes(4);
    expect(provider.getDocument().nodes[0]).toMatchObject({ kind: "notice", tone: "neutral" });

    unsub();
    await provider.refresh();
    expect(listener).toHaveBeenCalledTimes(4);
  });

  it("ignores stale in-flight refresh responses after reset()", async () => {
    let resolveView!: (doc: ExtensionViewDocument) => void;
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      getView: vi.fn(
        () =>
          new Promise<ExtensionViewDocument>((resolve) => {
            resolveView = resolve;
          }),
      ),
    };

    const provider = createRuntimeExtensionViewProvider("weather-widget", client, "Weather Widget");
    const listener = vi.fn();
    provider.subscribe(listener);

    const pending = provider.refresh();
    provider.reset();
    expect(listener).toHaveBeenCalledTimes(1);

    resolveView(makeValidViewDoc());
    await pending;

    expect(listener).toHaveBeenCalledTimes(1);
    expect(provider.getDocument().nodes[0]).toMatchObject({ kind: "notice", tone: "neutral" });
  });
});

describe("createRuntimeExtensionPlugin", () => {
  it("filters unknown capabilities, validates slot kinds, wires slot loaders, and resets view state on server_change/sign_out", async () => {
    const validDoc = makeValidViewDoc();
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      getView: vi.fn(() => Promise.resolve(validDoc)),
    };
    let capturedProvider: ReturnType<typeof createRuntimeExtensionViewProvider> | undefined;
    const plugin = createRuntimeExtensionPlugin(makeRuntimeEntry(), {
      client,
      createSlotLoader: (provider) => {
        capturedProvider = provider as ReturnType<typeof createRuntimeExtensionViewProvider>;
        return () => Promise.resolve({ default: { rendered: true } });
      },
    });

    expect(plugin.manifest.serverManaged).toBe(false);
    expect(plugin.manifest.defaultEnabled).toBe(true);
    expect(plugin.manifest.capabilities).toEqual(["ui_slots", "lifecycle"]);

    const kernel = createClientKernel({ platform: "desktop" });
    expect(kernel.registerPlugin(plugin)).toBe(true);

    const slots = kernel.resolveSlots("sidebar_section");
    expect(slots).toHaveLength(1);
    expect(slots[0]?.declaration.slotId).toBe("weather-sidebar");
    await expect(slots[0]?.loader()).resolves.toEqual({ default: { rendered: true } });

    expect(capturedProvider).toBeDefined();
    await capturedProvider?.refresh();
    expect(capturedProvider?.getDocument()).toBe(validDoc);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "a", serverId: "b" });
    expect(capturedProvider?.getDocument().nodes[0]).toMatchObject({ kind: "notice", tone: "neutral" });

    await capturedProvider?.refresh();
    expect(capturedProvider?.getDocument()).toBe(validDoc);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "b" });
    expect(capturedProvider?.getDocument().nodes[0]).toMatchObject({ kind: "notice", tone: "neutral" });
  });

  it("rejects invalid slot kinds", () => {
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [] })),
      getView: vi.fn(() => Promise.resolve(makeValidViewDoc())),
    };
    const badEntry = makeRuntimeEntry({
      uiSlots: [{ slot: "invalid_slot" as ClientSlotKind, slotId: "bad", title: "Bad" }],
    });

    expect(() => createRuntimeExtensionPlugin(badEntry, { client })).toThrow(/invalid slot kind/i);
  });
});

describe("syncRuntimeExtensions", () => {
  it("registers healthy enabled extensions, resolves slots, skips degraded/disabled/invalid entries, and unregisters removed ones", async () => {
    const healthy = makeRuntimeEntry();
    const degraded = makeRuntimeEntry({ id: "broken-ext", name: "Broken", healthStatus: "degraded" });
    const disabled = makeRuntimeEntry({ id: "muted-ext", name: "Muted", enabled: false });
    const invalidSlot = makeRuntimeEntry({
      id: "bad-slot-ext",
      name: "Bad Slot",
      uiSlots: [{ slot: "not_a_slot" as ClientSlotKind, slotId: "bad", title: "Bad" }],
    });

    let currentExtensions: RuntimeExtensionEntry[] = [healthy, degraded, disabled, invalidSlot];
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: currentExtensions })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: currentExtensions })),
      getView: vi.fn(() => Promise.resolve(makeValidViewDoc())),
    };

    const kernel = createClientKernel({ platform: "desktop" });
    const builtInId = "built-in-core";
    kernel.registerPlugin({
      manifest: {
        id: builtInId,
        name: "Built-in",
        version: "1.0.0",
        description: "Core plugin",
        capabilities: [],
      },
    });
    const trackedIds = new Set<string>();
    const createSlotLoader = () => () => Promise.resolve({ default: "RuntimeView" });

    // Include a runtime entry colliding with a built-in plugin to ensure built-ins stay untouched.
    currentExtensions = [...currentExtensions, makeRuntimeEntry({ id: builtInId, name: "Colliding", uiSlots: [], capabilities: [] })];

    const first = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(first.registered).toEqual(["weather-widget"]);
    expect(first.unregistered).toEqual([]);
    expect(first.skipped).toEqual(["broken-ext", "muted-ext", "bad-slot-ext", builtInId]);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(1);
    expect(kernel.resolveSlots("sidebar_section")[0]?.pluginId).toBe("weather-widget");

    // Subsequent sync with unchanged healthy entry is a no-op.
    const second = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(second.registered).toEqual([]);
    expect(second.unregistered).toEqual([]);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(1);

    // Deleting the extension from disk unregisters it cleanly while leaving built-in plugins intact.
    currentExtensions = [];
    const third = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(third.registered).toEqual([]);
    expect(third.unregistered).toEqual(["weather-widget"]);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.listPlugins().map((record) => record.manifest.id)).toEqual([builtInId]);
    expect(trackedIds.size).toBe(0);
  });

  it("stays enabled across syncServerPlugins and hot-reloads changed manifests and views", async () => {
    let entry = makeRuntimeEntry({ version: "1.0.0" });
    let doc = makeValidViewDoc();
    const getView = vi.fn(() => Promise.resolve(doc));
    const client: RuntimeExtensionClient = {
      list: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [entry] })),
      reload: vi.fn(() => Promise.resolve({ directory: "/ext", extensions: [entry] })),
      getView,
    };

    const kernel = createClientKernel({ platform: "desktop" });
    const trackedIds = new Set<string>();
    const createSlotLoader = () => () => Promise.resolve({ default: "RuntimeView" });

    const initial = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(initial.registered).toEqual(["weather-widget"]);

    // /api/plugins server sync does not list runtime extensions, so they must remain enabled.
    kernel.syncServerPlugins([]);
    expect(kernel.listPlugins().find((r) => r.manifest.id === "weather-widget")?.enabled).toBe(true);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(1);

    // Re-syncing an unchanged manifest refreshes view.json without re-registering the plugin.
    doc = { ...makeValidViewDoc(), title: "Updated Weather" };
    const refreshed = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(refreshed.registered).toEqual([]);
    expect(refreshed.unregistered).toEqual([]);
    expect(getView).toHaveBeenCalledWith("weather-widget");

    // Modifying manifest metadata or UI slots hot-reloads by replacing the registered plugin.
    entry = makeRuntimeEntry({
      version: "2.0.0",
      uiSlots: [{ slot: "settings_panel", slotId: "weather-settings", title: "Weather Settings", priority: 15 }],
    });
    const upgraded = await syncRuntimeExtensions(kernel, client, { createSlotLoader, trackedIds });
    expect(upgraded.registered).toEqual(["weather-widget"]);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(1);
    expect(kernel.listPlugins().find((r) => r.manifest.id === "weather-widget")?.manifest.version).toBe("2.0.0");
  });

  it("ignores aborted sync responses so stale requests cannot mutate or wipe newer extensions", async () => {
    const kernel = createClientKernel({ platform: "desktop" });
    const trackedIds = new Set<string>();
    const controller = new AbortController();
    let resolveSlowList!: (page: RuntimeExtensionsPage) => void;
    const slowPromise = new Promise<RuntimeExtensionsPage>((resolve) => {
      resolveSlowList = resolve;
    });

    const slowClient: RuntimeExtensionClient = {
      list: () => slowPromise,
      reload: () => slowPromise,
      getView: () => Promise.reject(new Error("unused")),
    };
    const fastClient: RuntimeExtensionClient = {
      list: () =>
        Promise.resolve({
          directory: "/srv-b/ext",
          extensions: [
            makeRuntimeEntry({
              id: "server-b-ext",
              name: "Server B",
              uiSlots: [{ slot: "sidebar_section", slotId: "b-sec", title: "B", priority: 10 }],
            }),
          ],
        }),
      reload: () => Promise.reject(new Error("unused")),
      getView: () => Promise.reject(new Error("unused")),
    };

    const slowRun = syncRuntimeExtensions(kernel, slowClient, { trackedIds, signal: controller.signal });
    controller.abort();
    const fastResult = await syncRuntimeExtensions(kernel, fastClient, { trackedIds });
    expect(fastResult.registered).toEqual(["server-b-ext"]);

    resolveSlowList({
      directory: "/srv-a/ext",
      extensions: [makeRuntimeEntry({ id: "server-a-ext", name: "Server A" })],
    });
    const slowResult = await slowRun;
    expect(slowResult).toEqual({ registered: [], unregistered: [], skipped: [] });
    expect(kernel.listPlugins().map((r) => r.manifest.id)).toEqual(["server-b-ext"]);
  });
});
