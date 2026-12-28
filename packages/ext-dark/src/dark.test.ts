import type { DarkConfigUpdateRequest, DarkConfigView, DarkSummaryResponse } from "@opensecond/api-types";
import {
  HOST_HTTP_TOKEN,
  createClientKernel,
  validateClientManifest,
  type HostHttpClient,
  type HostHttpOptions,
} from "@opensecond/client-kernel";
import { validateExtensionViewDocument, type ExtensionViewDocument } from "@opensecond/client-kernel/ui";
import { describe, expect, it, vi } from "vitest";
import {
  DARK_PLUGIN_ID,
  DARK_VIEW_ACTIONS,
  areDarkIsolationGuaranteesIntact,
  buildDarkSidebarView,
  createDarkClient,
  createDarkDeclarativeViewProvider,
  createDarkExtension,
  createDarkManifest,
  createDarkSummaryStore,
  formatDarkRepliesRatioLabel,
  formatDarkRoutingLabel,
  formatDarkSamplingLabel,
  getDarkStatusBadges,
} from "./index";

function makeSummary(overrides?: Partial<DarkSummaryResponse>): DarkSummaryResponse {
  return {
    pluginId: DARK_PLUGIN_ID,
    config: {
      preferLocal: true,
      allowCloudFallback: true,
      localTemperature: 0.1,
      localTopK: 50,
      localRepeatPenalty: 1.05,
      localMaxTokens: 8192,
    },
    isolation: {
      isolatedFileName: "dark.db",
      excludedFromBackups: true,
      zeroAssistantTools: true,
      zeroTurnHooks: true,
      storeInitialized: false,
    },
    routing: {
      cloudLabel: "Claude Opus",
      localLabel: "Qwen 3 Local",
      localConfigured: true,
      busy: false,
    },
    telemetry: {
      localReplies: 2,
      cloudFallbacks: 0,
      clears: 1,
      configUpdates: 1,
    },
    revisionsCount: 1,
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
  it("produces a valid default Dark Room manifest and merges overrides without mutating defaults", () => {
    const manifest = createDarkManifest();
    expect(manifest).toEqual({
      id: "dark",
      name: "Dark Room Policy",
      version: "0.1.0",
      description: "Off-the-record room isolation invariants, local-first routing policy, and local model sampling parameters.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
      activationEvents: ["onSlot:sidebar_section", "onEvent:dark.updated"],
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createDarkManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      uiSlots: [{ slot: "settings_panel", slotId: "dark-settings", title: "Dark Room Policy", priority: 50 }],
      activationEvents: ["onBoot"],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.activationEvents).toEqual(["onBoot"]);

    const clearedEvents = createDarkManifest({ activationEvents: [] });
    expect(() => validateClientManifest(clearedEvents)).not.toThrow();
    expect(clearedEvents.activationEvents).toEqual([]);

    expect(createDarkManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createDarkManifest().defaultEnabled).toBe(true);
    expect(createDarkManifest().activationEvents).toEqual(["onSlot:sidebar_section", "onEvent:dark.updated"]);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods, URL paths, and abort signals", async () => {
    const summary = makeSummary();
    const updatedConfig: DarkConfigView = { ...summary.config, allowCloudFallback: false };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(summary);
    post.mockResolvedValueOnce(updatedConfig);

    const client = createDarkClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary(controller.signal)).resolves.toEqual(summary);
    await expect(client.updateConfig({ allowCloudFallback: false })).resolves.toEqual(updatedConfig);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/dark/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/dark/summary", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/dark/config", { allowCloudFallback: false });
  });
});

describe("model", () => {
  it("checks isolation guarantees and formats routing labels for every mode combination", () => {
    const summary = makeSummary();
    expect(areDarkIsolationGuaranteesIntact(summary.isolation)).toBe(true);
    expect(areDarkIsolationGuaranteesIntact({ ...summary.isolation, excludedFromBackups: false })).toBe(false);
    expect(areDarkIsolationGuaranteesIntact({ ...summary.isolation, zeroAssistantTools: false })).toBe(false);
    expect(areDarkIsolationGuaranteesIntact({ ...summary.isolation, zeroTurnHooks: false })).toBe(false);

    expect(formatDarkRoutingLabel(summary)).toBe("Qwen 3 Local (cloud fallback)");
    expect(
      formatDarkRoutingLabel({
        config: { ...summary.config, allowCloudFallback: false },
        routing: { ...summary.routing, localLabel: "   " },
      }),
    ).toBe("Local model (local only)");
    expect(
      formatDarkRoutingLabel({
        config: { ...summary.config, allowCloudFallback: true },
        routing: { ...summary.routing, localConfigured: false },
      }),
    ).toBe("Claude Opus (local unconfigured)");
    expect(
      formatDarkRoutingLabel({
        config: { ...summary.config, allowCloudFallback: false },
        routing: { ...summary.routing, localConfigured: false },
      }),
    ).toBe("Local required (unconfigured)");
    expect(
      formatDarkRoutingLabel({
        config: { ...summary.config, preferLocal: false },
        routing: summary.routing,
      }),
    ).toBe("Claude Opus");
  });

  it("formats reply ratios, sampling labels, and ordered status badges", () => {
    const summary = makeSummary();
    expect(formatDarkRepliesRatioLabel(summary.telemetry)).toBe("2 local / 0 cloud");
    expect(formatDarkSamplingLabel(summary.config)).toBe("temp 0.10 · top-k 50 · rep 1.05 · max 8192");

    expect(getDarkStatusBadges(summary)).toEqual([
      { key: "isolation", label: "dark.db", tone: "success" },
      { key: "routing", label: "Local-first", tone: "accent" },
      { key: "fallback", label: "Cloud fallback on", tone: "neutral" },
      { key: "store", label: "Store uninitialized", tone: "neutral" },
    ]);

    const degradedCloudFirst = makeSummary({
      config: { ...summary.config, preferLocal: false, allowCloudFallback: false },
      isolation: { ...summary.isolation, zeroTurnHooks: false, storeInitialized: true },
      routing: { ...summary.routing, localConfigured: false },
    });
    expect(getDarkStatusBadges(degradedCloudFirst)).toEqual([
      { key: "isolation", label: "dark.db", tone: "warn" },
      { key: "routing", label: "Cloud-first", tone: "neutral" },
      { key: "fallback", label: "Local only", tone: "success" },
      { key: "store", label: "Store active", tone: "neutral" },
    ]);

    const localUnconfigured = makeSummary({
      routing: { ...summary.routing, localConfigured: false },
    });
    expect(getDarkStatusBadges(localUnconfigured)[1]).toEqual({
      key: "routing",
      label: "Local unconfigured",
      tone: "neutral",
    });
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<DarkSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createDarkSummaryStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(true);

    const p1 = store.refresh();
    const p2 = store.refresh(http);
    expect(p1).toBe(p2);
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(get).toHaveBeenCalledTimes(1);

    const summary = makeSummary();
    firstDeferred.resolve(summary);
    await p1;

    expect(store.getSnapshot()).toEqual({ summary, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createDarkSummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<DarkSummaryResponse>();
    const clientBDeferred = deferred<DarkSummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createDarkSummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ revisionsCount: 99 });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.revisionsCount).toBe(99);

    clientADeferred.resolve(makeSummary({ revisionsCount: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createDarkSummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, preferLocal: false });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const nextConfig: DarkConfigView = { ...initial.config, preferLocal: false, allowCloudFallback: false };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config).toEqual(nextConfig);
    expect(previousSummary?.config.preferLocal).toBe(true);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createDarkSummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Dark Room status" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<DarkSummaryResponse>();
    const second = deferred<DarkSummaryResponse>();
    const third = deferred<DarkSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createDarkSummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ revisionsCount: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ revisionsCount: 777 });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createDarkExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on dark events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ revisionsCount: 5 });
    const summary2 = makeSummary({ revisionsCount: 9 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createDarkSummaryStore();
    const slotComponent = { name: "DarkSettings" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createDarkExtension({
      manifest: {
        uiSlots: [{ slot: "settings_panel", slotId: "dark-settings", title: "Dark Room Policy", priority: 50 }],
      },
      store,
      slots: [
        {
          slotId: "dark-settings",
          loader: () => Promise.resolve({ default: slotComponent }),
        },
      ],
      onBoot: () => {
        events.push("boot");
      },
      onForeground: () => {
        events.push("foreground");
      },
      onServerChange: () => {
        events.push(`server_change:${store.getSnapshot().summary === null ? "cleared" : "kept"}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getSnapshot().summary === null ? "cleared" : "kept"}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);

    const resolvedSlots = kernel.resolveSlots("settings_panel");
    expect(resolvedSlots).toHaveLength(1);
    expect(resolvedSlots[0]?.declaration.slotId).toBe("dark-settings");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: DARK_PLUGIN_ID, topic: "dark_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: DARK_PLUGIN_ID, topic: "dark_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(DARK_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: DARK_PLUGIN_ID, topic: "dark_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createDarkSummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createDarkExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: DARK_PLUGIN_ID, topic: "dark_updated" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary);
  });
});

function expectValidRoundTrip(viewDoc: ExtensionViewDocument): ExtensionViewDocument {
  expect(() => validateExtensionViewDocument(viewDoc)).not.toThrow();
  const roundTripped = JSON.parse(JSON.stringify(viewDoc)) as ExtensionViewDocument;
  expect(roundTripped).toStrictEqual(viewDoc);
  expect(() => validateExtensionViewDocument(roundTripped)).not.toThrow();
  return roundTripped;
}

describe("view", () => {
  it("builds valid JSON-serializable sidebar views across idle, loading, error, intact, and degraded isolation states", () => {
    expectValidRoundTrip(buildDarkSidebarView({ summary: null, loading: false, error: null }));
    expectValidRoundTrip(buildDarkSidebarView({ summary: null, loading: true, error: null }));
    expectValidRoundTrip(buildDarkSidebarView({ summary: null, loading: false, error: "Unavailable" }));

    const intactDoc = expectValidRoundTrip(buildDarkSidebarView({ summary: makeSummary(), loading: false, error: null }));
    expect(intactDoc.id).toBe("dark.sidebar");
    const intactSection = intactDoc.nodes[0];
    expect(intactSection?.kind === "section" && intactSection.badge).toBe("Local-first");

    const degraded = makeSummary({
      routing: { ...makeSummary().routing, busy: true },
      isolation: { ...makeSummary().isolation, zeroTurnHooks: false, storeInitialized: true },
    });
    const degradedDoc = expectValidRoundTrip(buildDarkSidebarView({ summary: degraded, loading: false, error: null }));
    const degradedSection = degradedDoc.nodes[0];
    expect(degradedSection?.kind === "section" && degradedSection.badge).toBe("Busy");
    expect(
      degradedSection?.kind === "section" &&
        degradedSection.children.some((n) => n.kind === "notice" && n.id === "dark-isolation-warning" && n.tone === "warn"),
    ).toBe(true);
  });

  it("memoizes getDocument(), notifies subscribers, and routes actions via callbacks and getHttp fallback", async () => {
    const summary = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary);

    const store = createDarkSummaryStore(() => http);
    const onRefresh = vi.fn<() => Promise<void>>(() => Promise.resolve());
    const onOpenDarkRoom = vi.fn();
    const onUpdateConfig = vi.fn((patch: DarkConfigUpdateRequest): DarkConfigView => {
      const base = store.getSnapshot().summary?.config ?? summary.config;
      return {
        ...base,
        preferLocal: patch.preferLocal ?? base.preferLocal,
        allowCloudFallback: patch.allowCloudFallback ?? base.allowCloudFallback,
      };
    });
    const provider = createDarkDeclarativeViewProvider({ store, onRefresh, onOpenDarkRoom, onUpdateConfig });

    const listener = vi.fn();
    const unsub = provider.subscribe(listener);

    const initialDoc = provider.getDocument();
    expect(provider.getDocument()).toBe(initialDoc);
    expectValidRoundTrip(initialDoc);

    await store.refresh();
    const loadedDoc = provider.getDocument();
    expect(loadedDoc).not.toBe(initialDoc);
    expect(provider.getDocument()).toBe(loadedDoc);

    await provider.onAction?.({ actionId: DARK_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: DARK_VIEW_ACTIONS.openDarkRoom });
    await provider.onAction?.({ actionId: DARK_VIEW_ACTIONS.togglePreferLocal, value: false });
    await provider.onAction?.({ actionId: DARK_VIEW_ACTIONS.toggleAllowCloudFallback });
    await provider.onAction?.({ actionId: "unknown_action" });

    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onOpenDarkRoom).toHaveBeenCalledTimes(1);
    expect(onUpdateConfig).toHaveBeenNthCalledWith(1, { preferLocal: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(2, { allowCloudFallback: false });
    expect(store.getSnapshot().summary?.config).toMatchObject({
      preferLocal: false,
      allowCloudFallback: false,
    });

    const beforeUnsubCount = listener.mock.calls.length;
    unsub();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(beforeUnsubCount);

    const fallbackHttp = makeMockHttp();
    fallbackHttp.get.mockResolvedValueOnce(summary);
    fallbackHttp.post.mockResolvedValueOnce({ ...summary.config, allowCloudFallback: false });
    const fallbackProvider = createDarkDeclarativeViewProvider({ store, getHttp: () => fallbackHttp.http });

    await fallbackProvider.onAction?.({ actionId: DARK_VIEW_ACTIONS.refresh });
    await fallbackProvider.onAction?.({ actionId: DARK_VIEW_ACTIONS.toggleAllowCloudFallback, value: false });
    expect(fallbackHttp.post).toHaveBeenCalledWith("/api/plugins/dark/config", { allowCloudFallback: false });
    expect(store.getSnapshot().summary?.config.allowCloudFallback).toBe(false);
  });
});
