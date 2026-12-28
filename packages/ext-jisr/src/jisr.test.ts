import type { JisrConfigUpdateRequest, JisrConfigView, JisrStatusResponse } from "@opensecond/api-types";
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
  JISR_PLUGIN_ID,
  JISR_VIEW_ACTIONS,
  buildJisrSettingsView,
  createJisrClient,
  createJisrDeclarativeViewProvider,
  createJisrExtension,
  createJisrManifest,
  createJisrStatusStore,
  formatJisrConnectorName,
  formatJisrConnectorsRatioLabel,
  formatJisrModeLabel,
  formatJisrStorageModeLabel,
  formatJisrWebhooksRatioLabel,
  getJisrStatusBadges,
  hasDegradedJisrConnectors,
} from "./index";

function makeStatus(overrides?: Partial<JisrStatusResponse>): JisrStatusResponse {
  return {
    pluginId: JISR_PLUGIN_ID,
    inboundOnly: true,
    availableConnectors: ["github"],
    storageMode: "file",
    pollerActive: false,
    config: {
      enabled: false,
      backgroundPolling: false,
      injectTurnContext: false,
      pollIntervalSecs: 60,
      idlePollIntervalSecs: 300,
      maxContextTokens: 240,
      sqlitePath: "./jisr.db",
    },
    connectors: {
      configuredCount: 1,
      enabledCount: 1,
      healthyCount: 1,
      warnCount: 0,
      downCount: 0,
    },
    telemetry: {
      eventsIngested: 4,
      eventsDeduped: 1,
      syncRuns: 2,
      syncFailures: 0,
      webhooksReceived: 3,
      webhooksRejected: 0,
      webhooksIgnored: 1,
    },
    storedEventsCount: 4,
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
  it("produces a valid default Jisr manifest and merges overrides without mutating defaults", () => {
    const manifest = createJisrManifest();
    expect(manifest).toEqual({
      id: "jisr",
      name: "Jisr Bridges",
      version: "0.1.0",
      description: "Strictly inbound-only external connector bridge, connector health status, and webhook telemetry.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
      activationEvents: ["onSlot:settings_panel"],
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createJisrManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      uiSlots: [{ slot: "settings_panel", slotId: "jisr-settings", title: "Jisr Bridges", priority: 60 }],
      activationEvents: ["onEvent:jisr.updated"],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.activationEvents).toEqual(["onEvent:jisr.updated"]);

    const clearedEvents = createJisrManifest({ activationEvents: [] });
    expect(() => validateClientManifest(clearedEvents)).not.toThrow();
    expect(clearedEvents.activationEvents).toEqual([]);

    expect(createJisrManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createJisrManifest().defaultEnabled).toBe(true);
    expect(createJisrManifest().activationEvents).toEqual(["onSlot:settings_panel"]);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods, URL paths, and abort signals", async () => {
    const status = makeStatus();
    const updatedConfig: JisrConfigView = { ...status.config, enabled: true };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(status);
    post.mockResolvedValueOnce(updatedConfig);

    const client = createJisrClient(http);
    const controller = new AbortController();

    await expect(client.getStatus()).resolves.toEqual(status);
    await expect(client.getStatus(controller.signal)).resolves.toEqual(status);
    await expect(client.updateConfig({ enabled: true })).resolves.toEqual(updatedConfig);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/jisr/status");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/jisr/status", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/jisr/config", { enabled: true });
  });
});

describe("model", () => {
  it("formats mode, ratios, storage mode, connector names, badges, and degradation state", () => {
    const status = makeStatus();

    expect(formatJisrModeLabel({ enabled: true })).toBe("Active");
    expect(formatJisrModeLabel({ enabled: false })).toBe("Disabled");
    expect(formatJisrConnectorsRatioLabel(status.connectors)).toBe("1 / 1");
    expect(formatJisrWebhooksRatioLabel(status.telemetry)).toBe("3 / 0");
    expect(formatJisrStorageModeLabel("file")).toBe("SQLite file");
    expect(formatJisrStorageModeLabel("in_memory")).toBe("In-memory");

    expect(formatJisrConnectorName("github")).toBe("GitHub");
    expect(formatJisrConnectorName("  GitHub ")).toBe("GitHub");
    expect(formatJisrConnectorName("linear")).toBe("Linear");
    expect(formatJisrConnectorName("   ")).toBe("");

    expect(getJisrStatusBadges(status)).toEqual([
      { key: "dir", label: "Inbound-only", tone: "success" },
      { key: "db", label: "SQLite file", tone: "accent" },
      { key: "gh", label: "GitHub", tone: "neutral" },
    ]);

    expect(
      getJisrStatusBadges({
        inboundOnly: false,
        storageMode: "in_memory",
        availableConnectors: ["", "linear"],
      }),
    ).toEqual([
      { key: "db", label: "In-memory", tone: "neutral" },
      { key: "linear", label: "Linear", tone: "neutral" },
    ]);

    expect(hasDegradedJisrConnectors({ warnCount: 0, downCount: 0 })).toBe(false);
    expect(hasDegradedJisrConnectors({ warnCount: 1, downCount: 0 })).toBe(true);
    expect(hasDegradedJisrConnectors({ warnCount: 0, downCount: 1 })).toBe(true);
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<JisrStatusResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createJisrStatusStore(() => http);
    const listener = vi.fn();
    const unsub = store.subscribe(listener);

    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(true);

    const p1 = store.refresh();
    const p2 = store.refresh(http);
    expect(p1).toBe(p2);
    expect(store.getSnapshot()).toEqual({ status: null, loading: true, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(get).toHaveBeenCalledTimes(1);

    const status = makeStatus();
    firstDeferred.resolve(status);
    await p1;

    expect(store.getSnapshot()).toEqual({ status, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createJisrStatusStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<JisrStatusResponse>();
    const clientBDeferred = deferred<JisrStatusResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createJisrStatusStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const statusB = makeStatus({ storedEventsCount: 99 });
    clientBDeferred.resolve(statusB);
    await refreshB;
    expect(store.getSnapshot().status?.storedEventsCount).toBe(99);

    clientADeferred.resolve(makeStatus({ storedEventsCount: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ status: statusB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeStatus();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createJisrStatusStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, enabled: true });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousStatus = store.getSnapshot().status;
    const nextConfig: JisrConfigView = { ...initial.config, enabled: true, injectTurnContext: true };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().status).not.toBe(previousStatus);
    expect(store.getSnapshot().status?.config).toEqual(nextConfig);
    expect(previousStatus?.config.enabled).toBe(false);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createJisrStatusStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: "Failed to load Jisr status" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<JisrStatusResponse>();
    const second = deferred<JisrStatusResponse>();
    const third = deferred<JisrStatusResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createJisrStatusStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeStatus({ storedEventsCount: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ status: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ status: null, loading: true, error: null });

    const freshStatus = makeStatus({ storedEventsCount: 777 });
    third.resolve(freshStatus);
    await p3;
    expect(store.getSnapshot()).toEqual({ status: freshStatus, loading: false, error: null });
  });
});

describe("createJisrExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on jisr events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const status1 = makeStatus({ storedEventsCount: 5 });
    const status2 = makeStatus({ storedEventsCount: 9 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(status1).mockResolvedValueOnce(status2);

    const events: string[] = [];
    const store = createJisrStatusStore();
    const slotComponent = { name: "JisrSettings" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createJisrExtension({
      manifest: {
        uiSlots: [{ slot: "settings_panel", slotId: "jisr-settings", title: "Jisr Bridges", priority: 60 }],
      },
      store,
      slots: [
        {
          slotId: "jisr-settings",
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
        events.push(`server_change:${store.getSnapshot().status === null ? "cleared" : "kept"}`);
      },
      onSignOut: () => {
        events.push(`sign_out:${store.getSnapshot().status === null ? "cleared" : "kept"}`);
      },
    });

    expect(kernel.registerPlugin(plugin)).toBe(true);

    const resolvedSlots = kernel.resolveSlots("settings_panel");
    expect(resolvedSlots).toHaveLength(1);
    expect(resolvedSlots[0]?.declaration.slotId).toBe("jisr-settings");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: JISR_PLUGIN_ID, topic: "jisr_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().status).toEqual(status1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: JISR_PLUGIN_ID, topic: "jisr_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().status).toEqual(status2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ status: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(JISR_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: JISR_PLUGIN_ID, topic: "jisr_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const status = makeStatus();
    customHttp.get.mockResolvedValueOnce(status);

    const store = createJisrStatusStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createJisrExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: JISR_PLUGIN_ID, topic: "jisr_updated" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().status).toEqual(status);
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
  it("builds valid JSON-serializable settings views across idle, loading, error, healthy, warn, and down connector states", () => {
    expectValidRoundTrip(buildJisrSettingsView({ status: null, loading: false, error: null }));
    expectValidRoundTrip(buildJisrSettingsView({ status: null, loading: true, error: null }));
    expectValidRoundTrip(buildJisrSettingsView({ status: null, loading: false, error: "Connection refused" }));
    expectValidRoundTrip(buildJisrSettingsView({ status: makeStatus(), loading: false, error: null }));

    const warnStatus = makeStatus({
      pollerActive: true,
      connectors: { ...makeStatus().connectors, warnCount: 1, downCount: 0 },
    });
    const warnDoc = expectValidRoundTrip(buildJisrSettingsView({ status: warnStatus, loading: false, error: null }));
    const warnOverview = warnDoc.nodes.find((n) => n.kind === "section" && n.id === "jisr-overview");
    expect(
      warnOverview?.kind === "section" &&
        warnOverview.children.some((n) => n.kind === "notice" && n.id === "jisr-degraded-connectors" && n.tone === "warn"),
    ).toBe(true);

    const downStatus = makeStatus({
      connectors: { ...makeStatus().connectors, warnCount: 0, downCount: 2 },
    });
    const downDoc = expectValidRoundTrip(buildJisrSettingsView({ status: downStatus, loading: false, error: null }));
    const downOverview = downDoc.nodes.find((n) => n.kind === "section" && n.id === "jisr-overview");
    expect(
      downOverview?.kind === "section" &&
        downOverview.children.some((n) => n.kind === "notice" && n.id === "jisr-degraded-connectors" && n.tone === "danger"),
    ).toBe(true);
  });

  it("memoizes getDocument(), notifies subscribers, and routes actions via callbacks and getHttp fallback", async () => {
    const status = makeStatus();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(status);

    const store = createJisrStatusStore(() => http);
    const onRefresh = vi.fn<() => Promise<void>>(() => Promise.resolve());
    const onUpdateConfig = vi.fn((patch: JisrConfigUpdateRequest): JisrConfigView => {
      const base = store.getSnapshot().status?.config ?? status.config;
      return {
        ...base,
        enabled: patch.enabled ?? base.enabled,
        injectTurnContext: patch.injectTurnContext ?? base.injectTurnContext,
        backgroundPolling: patch.backgroundPolling ?? base.backgroundPolling,
      };
    });
    const provider = createJisrDeclarativeViewProvider({ store, onRefresh, onUpdateConfig });

    const listener = vi.fn();
    const unsub = provider.subscribe(listener);

    const initialDoc = provider.getDocument();
    expect(provider.getDocument()).toBe(initialDoc);
    expectValidRoundTrip(initialDoc);

    await store.refresh();
    const loadedDoc = provider.getDocument();
    expect(loadedDoc).not.toBe(initialDoc);
    expect(provider.getDocument()).toBe(loadedDoc);

    await provider.onAction?.({ actionId: JISR_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: JISR_VIEW_ACTIONS.toggleEnabled, value: true });
    await provider.onAction?.({ actionId: JISR_VIEW_ACTIONS.toggleInjectTurnContext });
    await provider.onAction?.({ actionId: JISR_VIEW_ACTIONS.toggleBackgroundPolling, value: true });
    await provider.onAction?.({ actionId: "unknown_action" });

    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onUpdateConfig).toHaveBeenNthCalledWith(1, { enabled: true });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(2, { injectTurnContext: true });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(3, { backgroundPolling: true });
    expect(store.getSnapshot().status?.config).toMatchObject({
      enabled: true,
      injectTurnContext: true,
      backgroundPolling: true,
    });

    const beforeUnsubCount = listener.mock.calls.length;
    unsub();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(beforeUnsubCount);

    const fallbackHttp = makeMockHttp();
    fallbackHttp.get.mockResolvedValueOnce(status);
    fallbackHttp.post.mockResolvedValueOnce({ ...status.config, enabled: true });
    const fallbackProvider = createJisrDeclarativeViewProvider({ store, getHttp: () => fallbackHttp.http });

    await fallbackProvider.onAction?.({ actionId: JISR_VIEW_ACTIONS.refresh });
    await fallbackProvider.onAction?.({ actionId: JISR_VIEW_ACTIONS.toggleEnabled, value: true });
    expect(fallbackHttp.post).toHaveBeenCalledWith("/api/plugins/jisr/config", { enabled: true });
    expect(store.getSnapshot().status?.config.enabled).toBe(true);
  });
});
