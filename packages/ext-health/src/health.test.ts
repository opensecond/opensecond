import type {
  HealthConfigUpdateRequest,
  HealthConfigView,
  HealthPluginSummaryResponse,
  HealthSaved,
  HealthUpload,
} from "@opensecond/api-types";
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
  HEALTH_PLUGIN_ID,
  HEALTH_VIEW_ACTIONS,
  buildHealthSettingsView,
  buildHealthSidebarView,
  createHealthClient,
  createHealthDeclarativeViewProvider,
  createHealthExtension,
  createHealthManifest,
  createHealthSummaryStore,
  formatHealthExerciseLabel,
  formatHealthStepsLabel,
  hasTodayHealthActivity,
} from "./index";

function makeSummary(overrides?: Partial<HealthPluginSummaryResponse>): HealthPluginSummaryResponse {
  return {
    pluginId: HEALTH_PLUGIN_ID,
    config: {
      turnContextEnabled: true,
      autoCloseWalkTasks: true,
      stepsTarget: 8000,
      minWalkMinutes: 20,
    },
    today: {
      date: "2026-12-28",
      steps: 6420,
      exerciseMin: 28,
      moveMin: 24,
      stepsTarget: 8000,
      openWalkTasks: 1,
    },
    sync: {
      healthAt: "2026-12-28T12:00:00Z",
      screentimeAt: null,
      timeZone: "UTC",
      notSentWhy: null,
      notSentAt: null,
      loggedWalkDays: 1,
    },
    counts: {
      syncEventsCount: 2,
      walkClosuresCount: 1,
      contextFramesServed: 3,
      taskEventsObserved: 4,
    },
    recentSyncEvents: [],
    recentWalkClosures: [],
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
  it("produces a valid default Health manifest and merges overrides without mutating defaults", () => {
    const manifest = createHealthManifest();
    expect(manifest).toEqual({
      id: "health",
      name: "Health",
      version: "0.1.0",
      description: "Personal Health summaries, daily activity metrics, and walk task tracking.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
      activationEvents: ["onSlot:settings_panel", "onSlot:sidebar_section"],
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createHealthManifest({
      platforms: ["mobile"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      dependsOn: ["settings"],
      uiSlots: [{ slot: "settings_panel", slotId: "health-settings-row", title: "Share Health", priority: 60 }],
      activationEvents: ["onBoot"],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.platforms).toEqual(["mobile"]);
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(customized.activationEvents).toEqual(["onBoot"]);

    const clearedEvents = createHealthManifest({ activationEvents: [] });
    expect(() => validateClientManifest(clearedEvents)).not.toThrow();
    expect(clearedEvents.activationEvents).toEqual([]);

    expect(createHealthManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createHealthManifest().defaultEnabled).toBe(true);
    expect(createHealthManifest().activationEvents).toEqual(["onSlot:settings_panel", "onSlot:sidebar_section"]);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods and URL paths", async () => {
    const summary = makeSummary();
    const updatedConfig: HealthConfigView = { ...summary.config, autoCloseWalkTasks: false };
    const saved: HealthSaved = { ok: true, saved: 2 };
    const upload: HealthUpload = { tz: "UTC", days: [{ date: "2026-12-28", steps: 6420 }] };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(summary);
    post.mockResolvedValueOnce(updatedConfig).mockResolvedValueOnce(saved);

    const client = createHealthClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary(controller.signal)).resolves.toEqual(summary);
    await expect(client.updateConfig({ autoCloseWalkTasks: false })).resolves.toEqual(updatedConfig);
    await expect(client.uploadDaily(upload)).resolves.toEqual(saved);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/health/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/health/summary", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/health/config", { autoCloseWalkTasks: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/health", upload);
  });
});

describe("model", () => {
  it("formats steps labels for null, undefined, zero, and rounded numbers", () => {
    expect(formatHealthStepsLabel({ steps: null, stepsTarget: 8000 })).toBe("No steps synced today");
    expect(formatHealthStepsLabel({ steps: undefined, stepsTarget: 8000 })).toBe("No steps synced today");
    expect(formatHealthStepsLabel({ steps: 0, stepsTarget: 8000 })).toBe("0 / 8000 steps");
    expect(formatHealthStepsLabel({ steps: 6420.6, stepsTarget: 7999.4 })).toBe("6421 / 7999 steps");
  });

  it("formats exercise labels with singular/plural walk counts", () => {
    expect(formatHealthExerciseLabel({ exerciseMin: 28.4, openWalkTasks: 1 })).toBe("28m exercise · 1 open walk");
    expect(formatHealthExerciseLabel({ exerciseMin: 28.6, openWalkTasks: 2 })).toBe("29m exercise · 2 open walks");
    expect(formatHealthExerciseLabel({ exerciseMin: 0, openWalkTasks: 0 })).toBe("0m exercise · 0 open walks");
    expect(formatHealthExerciseLabel({ exerciseMin: null, openWalkTasks: 1 })).toBe("1 open walk task");
    expect(formatHealthExerciseLabel({ exerciseMin: undefined, openWalkTasks: 3 })).toBe("3 open walk tasks");
  });

  it("detects today health activity accurately", () => {
    expect(hasTodayHealthActivity({ steps: null, openWalkTasks: 0 })).toBe(false);
    expect(hasTodayHealthActivity({ steps: undefined, openWalkTasks: 0 })).toBe(false);
    expect(hasTodayHealthActivity({ steps: 0, openWalkTasks: 0 })).toBe(true);
    expect(hasTodayHealthActivity({ steps: null, openWalkTasks: 1 })).toBe(true);
    expect(hasTodayHealthActivity({ steps: 4000, openWalkTasks: 0 })).toBe(true);
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<HealthPluginSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createHealthSummaryStore(() => http);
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
    const store = createHealthSummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<HealthPluginSummaryResponse>();
    const clientBDeferred = deferred<HealthPluginSummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createHealthSummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ today: { ...makeSummary().today, steps: 9500 } });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.today.steps).toBe(9500);

    clientADeferred.resolve(makeSummary({ today: { ...makeSummary().today, steps: 1200 } }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createHealthSummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, stepsTarget: 10000 });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const nextConfig: HealthConfigView = { ...initial.config, stepsTarget: 10000, autoCloseWalkTasks: false };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config).toEqual(nextConfig);
    expect(previousSummary?.config.stepsTarget).toBe(8000);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createHealthSummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Health summary" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<HealthPluginSummaryResponse>();
    const second = deferred<HealthPluginSummaryResponse>();
    const third = deferred<HealthPluginSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createHealthSummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ today: { ...makeSummary().today, steps: 111 } }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ today: { ...makeSummary().today, steps: 7777 } });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createHealthExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on health events, ignores other plugins, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ today: { ...makeSummary().today, steps: 5000 } });
    const summary2 = makeSummary({ today: { ...makeSummary().today, steps: 8200 } });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createHealthSummaryStore();
    const slotComponent = { name: "HealthSidebar" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createHealthExtension({
      manifest: {
        uiSlots: [{ slot: "sidebar_section", slotId: "health-sidebar", title: "Health", priority: 40 }],
      },
      store,
      slots: [
        {
          slotId: "health-sidebar",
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

    const resolvedSlots = kernel.resolveSlots("sidebar_section");
    expect(resolvedSlots).toHaveLength(1);
    expect(resolvedSlots[0]?.declaration.slotId).toBe("health-sidebar");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "focus", topic: "focus_changed" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: HEALTH_PLUGIN_ID, topic: "health_synced" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: HEALTH_PLUGIN_ID, topic: "health_synced" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(HEALTH_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: HEALTH_PLUGIN_ID, topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createHealthSummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createHealthExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: HEALTH_PLUGIN_ID, topic: "health_synced" })).toBe(1);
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
  it("builds valid JSON-serializable settings views across idle, loading, error, and populated states", () => {
    expectValidRoundTrip(buildHealthSettingsView({ summary: null, loading: false, error: null }));
    const loadingDoc = expectValidRoundTrip(buildHealthSettingsView({ summary: null, loading: true, error: null }));
    expect(loadingDoc.nodes.some((n) => n.kind === "notice" && n.id === "health-loading")).toBe(true);

    const errorDoc = expectValidRoundTrip(buildHealthSettingsView({ summary: null, loading: false, error: "Server offline" }));
    expect(errorDoc.nodes.some((n) => n.kind === "notice" && n.id === "health-error" && n.tone === "danger")).toBe(true);

    const summary = makeSummary({
      sync: { ...makeSummary().sync, notSentWhy: "Background refresh disabled", timeZone: null, healthAt: null },
      today: { ...makeSummary().today, steps: null, exerciseMin: null },
    });
    const populatedDoc = expectValidRoundTrip(buildHealthSettingsView({ summary, loading: false, error: null }));
    expect(populatedDoc.id).toBe("health.settings");
    expect(populatedDoc.nodes.some((n) => n.kind === "section" && n.id === "health-config")).toBe(true);
    expect(populatedDoc.nodes.some((n) => n.kind === "section" && n.id === "health-sync")).toBe(true);
  });

  it("builds valid JSON-serializable sidebar views across loading, error, empty activity, and active states", () => {
    expectValidRoundTrip(buildHealthSidebarView({ summary: null, loading: true, error: null }));
    expectValidRoundTrip(buildHealthSidebarView({ summary: null, loading: false, error: "Offline" }));

    const emptySummary = makeSummary({ today: { ...makeSummary().today, steps: null, exerciseMin: null, openWalkTasks: 0 } });
    const emptyDoc = expectValidRoundTrip(buildHealthSidebarView({ summary: emptySummary, loading: false, error: null }));
    const emptySection = emptyDoc.nodes[0];
    expect(emptySection?.kind === "section" && emptySection.defaultExpanded).toBe(false);

    const activeDoc = expectValidRoundTrip(buildHealthSidebarView({ summary: makeSummary(), loading: false, error: null }));
    const activeSection = activeDoc.nodes[0];
    expect(activeSection?.kind === "section" && activeSection.badge).toBe("1");
    expect(activeSection?.kind === "section" && activeSection.children[0]?.kind === "list_row").toBe(true);
  });

  it("memoizes getDocument(), notifies subscribers, and routes settings & sidebar actions via callbacks", async () => {
    const summary = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary);

    const store = createHealthSummaryStore(() => http);
    const onRefresh = vi.fn<() => Promise<void>>(() => Promise.resolve());
    const onOpenSettings = vi.fn();
    const onUpdateConfig = vi.fn((patch: HealthConfigUpdateRequest): HealthConfigView => {
      const base = store.getSnapshot().summary?.config ?? summary.config;
      return {
        turnContextEnabled: patch.turnContextEnabled ?? base.turnContextEnabled,
        autoCloseWalkTasks: patch.autoCloseWalkTasks ?? base.autoCloseWalkTasks,
        stepsTarget: patch.stepsTarget ?? base.stepsTarget,
        minWalkMinutes: patch.minWalkMinutes ?? base.minWalkMinutes,
      };
    });

    const provider = createHealthDeclarativeViewProvider({
      store,
      surface: "settings",
      onRefresh,
      onUpdateConfig,
      onOpenSettings,
    });

    const listener = vi.fn();
    const unsub = provider.subscribe(listener);

    const initialDoc = provider.getDocument();
    expect(provider.getDocument()).toBe(initialDoc);
    expectValidRoundTrip(initialDoc);

    await store.refresh();
    const loadedDoc = provider.getDocument();
    expect(loadedDoc).not.toBe(initialDoc);
    expect(provider.getDocument()).toBe(loadedDoc);
    expect(listener).toHaveBeenCalledTimes(2);

    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.openSettings });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.toggleTurnContext, value: false });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.toggleAutoCloseWalkTasks });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.setStepsTarget, value: "10000" });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.setMinWalkMinutes, value: 30 });
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.setStepsTarget, value: "bad" });
    await provider.onAction?.({ actionId: "unknown_action" });

    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onOpenSettings).toHaveBeenCalledTimes(1);
    expect(onUpdateConfig).toHaveBeenNthCalledWith(1, { turnContextEnabled: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(2, { autoCloseWalkTasks: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(3, { stepsTarget: 10000 });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(4, { minWalkMinutes: 30 });
    expect(onUpdateConfig).toHaveBeenCalledTimes(4);
    expect(store.getSnapshot().summary?.config).toEqual({
      turnContextEnabled: false,
      autoCloseWalkTasks: false,
      stepsTarget: 10000,
      minWalkMinutes: 30,
    });

    const beforeUnsubCount = listener.mock.calls.length;
    unsub();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(beforeUnsubCount);

    const sidebarProvider = createHealthDeclarativeViewProvider({ store, surface: "sidebar", onOpenSettings });
    expect(sidebarProvider.getDocument().id).toBe("health.sidebar");
    expectValidRoundTrip(sidebarProvider.getDocument());
    await sidebarProvider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.openSettings });
    expect(onOpenSettings).toHaveBeenCalledTimes(2);
  });

  it("falls back to getHttp client for refresh and config updates when callbacks are omitted", async () => {
    const summary = makeSummary();
    const updatedConfig: HealthConfigView = { ...summary.config, turnContextEnabled: false };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValueOnce(summary);
    post.mockResolvedValueOnce(updatedConfig);

    const store = createHealthSummaryStore();
    const provider = createHealthDeclarativeViewProvider({ store, getHttp: () => http });

    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.refresh });
    expect(get).toHaveBeenCalledWith("/api/plugins/health/summary");
    await provider.onAction?.({ actionId: HEALTH_VIEW_ACTIONS.toggleTurnContext, value: false });
    expect(post).toHaveBeenCalledWith("/api/plugins/health/config", { turnContextEnabled: false });
    expect(store.getSnapshot().summary?.config.turnContextEnabled).toBe(false);
  });
});
