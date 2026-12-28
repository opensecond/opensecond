import type {
  WakeConfigView,
  WakeFitApplyResponse,
  WakeFitResponse,
  WakeReceiptsResponse,
  WakeSummaryResponse,
} from "@opensecond/api-types";
import {
  HOST_HTTP_TOKEN,
  createClientKernel,
  validateClientManifest,
  type HostHttpClient,
  type HostHttpOptions,
} from "@opensecond/client-kernel";
import { describe, expect, it, vi } from "vitest";
import {
  DEFAULT_WAKE_SUMMARY_QUERY,
  WAKE_PLUGIN_ID,
  createWakeClient,
  createWakeExtension,
  createWakeManifest,
  createWakeSummaryStore,
  formatWakeAlwaysKinds,
  formatWakeAskLabel,
  formatWakeCostPairLabel,
  formatWakeFitLossLabel,
  formatWakeFitSamplesLabel,
  formatWakeForgettingLabel,
  formatWakePercent,
  formatWakePrecisionRecallLabel,
  formatWakeVerdictsLabel,
  getWakeModeTone,
  getWakeReceiptOutcomeTone,
  parseWakeAlwaysKinds,
} from "./index";

function makeSummary(overrides?: Partial<WakeSummaryResponse>): WakeSummaryResponse {
  return {
    config: {
      actGain: 10,
      actThreshold: 0.8,
      alwaysWakeKinds: ["mention", "approval"],
      askEffort: 2,
      askEnabled: true,
      askMinStakes: 1,
      askThreshold: 0.35,
      baseCost: 1.5,
      cusumThreshold: 4.5,
      digestAfterSecs: 3600,
      forgetting: true,
      forgettingHalfLifeSecs: 7 * 86_400,
      minFitSamples: 20,
      missCost: 5,
      mode: "active",
      quietHoursPenalty: 4.0,
      wrongActCost: 3,
    },
    days: 7,
    receipts: 25,
    score: {
      appliedAsk: 3,
      askNoReply: 1,
      askReplied: 2,
      joined: 20,
      missed: 2,
      precision: 0.824,
      randomPrecision: 0.4,
      realNoReplyRate: 0.15,
      recall: 0.905,
      replied: 14,
      saved: 5,
      trueWakes: 12,
      wastedWakes: 2,
      worked: 3,
      wouldAsk: 3,
      wouldDefer: 4,
      wouldDrop: 5,
      wouldWake: 13,
    },
    sources: [],
    ...overrides,
  };
}

function makeFit(overrides?: Partial<WakeFitResponse>): WakeFitResponse {
  return {
    baseCost: 2.2,
    canApply: true,
    current: { trueWakes: 9, wastedWakes: 1, missed: 2, saved: 13 },
    currentBaseCost: 1.5,
    currentLoss: 10,
    currentQuietHoursPenalty: 4.0,
    days: 7,
    daytimeSamples: 20,
    fitted: { trueWakes: 9, wastedWakes: 0, missed: 2, saved: 14 },
    fittedLoss: 8,
    minSamples: 20,
    quietHoursPenalty: null,
    quietSamples: 5,
    random: { precision: 0.4, recall: 0.4, expectedLoss: 12 },
    samples: 25,
    wakeAll: { trueWakes: 11, wastedWakes: 14, missed: 0, saved: 0 },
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
  it("produces a valid default Wake manifest and merges overrides without mutating defaults", () => {
    const manifest = createWakeManifest();
    expect(manifest).toEqual({
      id: "wake",
      name: "Wake",
      version: "0.1.0",
      description: "Value-of-Computation gate for event wakes with online forgetting, receipts, and cost-constant fitting.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createWakeManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      uiSlots: [{ slot: "settings_panel", slotId: "wake-settings", title: "Wake", priority: 50 }],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(createWakeManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createWakeManifest().defaultEnabled).toBe(true);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods, URL paths, query parameters, and abort signals", async () => {
    const summary = makeSummary();
    const receipts: WakeReceiptsResponse = { receipts: [] };
    const fit = makeFit();
    const applied: WakeFitApplyResponse = {
      applied: true,
      appliedBaseCost: 2.2,
      config: { ...summary.config, baseCost: 2.2 },
      currentLoss: 10,
      days: 7,
      fittedLoss: 8,
      minSamples: 20,
      previousBaseCost: 1.5,
      previousQuietHoursPenalty: 4.0,
      samples: 25,
    };
    const updatedConfig: WakeConfigView = { ...summary.config, mode: "shadow" };

    const { http, get, post } = makeMockHttp();
    get
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(receipts)
      .mockResolvedValueOnce(receipts)
      .mockResolvedValueOnce(fit)
      .mockResolvedValueOnce(fit);
    post.mockResolvedValueOnce(applied).mockResolvedValueOnce(applied).mockResolvedValueOnce(updatedConfig);

    const client = createWakeClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary({ days: 7 })).resolves.toEqual(summary);
    await expect(client.getSummary({ days: 14, limit: 50 }, controller.signal)).resolves.toEqual(summary);
    await expect(client.getReceipts()).resolves.toEqual(receipts);
    await expect(client.getReceipts({ days: 7, limit: 15 }, controller.signal)).resolves.toEqual(receipts);
    await expect(client.getFit()).resolves.toEqual(fit);
    await expect(client.getFit({ days: 30 }, controller.signal)).resolves.toEqual(fit);
    await expect(client.applyFit()).resolves.toEqual(applied);
    await expect(client.applyFit({ days: 7 })).resolves.toEqual(applied);
    await expect(client.updateConfig({ mode: "shadow" })).resolves.toEqual(updatedConfig);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/wake/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/wake/summary", { query: { days: 7 } });
    expect(get).toHaveBeenNthCalledWith(3, "/api/plugins/wake/summary", {
      query: { days: 14, limit: 50 },
      signal: controller.signal,
    });
    expect(get).toHaveBeenNthCalledWith(4, "/api/plugins/wake/receipts");
    expect(get).toHaveBeenNthCalledWith(5, "/api/plugins/wake/receipts", {
      query: { days: 7, limit: 15 },
      signal: controller.signal,
    });
    expect(get).toHaveBeenNthCalledWith(6, "/api/plugins/wake/fit");
    expect(get).toHaveBeenNthCalledWith(7, "/api/plugins/wake/fit", { query: { days: 30 }, signal: controller.signal });

    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/wake/fit/apply", {});
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/wake/fit/apply", { days: 7 });
    expect(post).toHaveBeenNthCalledWith(3, "/api/plugins/wake/config", { mode: "shadow" });
  });
});

describe("model", () => {
  it("formats percentages, scoreboard labels, toggles, kinds, fit progress, and badge tones", () => {
    const summary = makeSummary();
    const fit = makeFit();

    expect(formatWakePercent(0.824)).toBe("82%");
    expect(formatWakePercent(0)).toBe("0%");
    expect(formatWakePercent(null)).toBe("—");
    expect(formatWakePercent(undefined)).toBe("—");
    expect(formatWakePercent(Number.POSITIVE_INFINITY)).toBe("—");

    expect(getWakeModeTone("active")).toBe("success");
    expect(getWakeModeTone("shadow")).toBe("neutral");
    expect(getWakeModeTone("off")).toBe("neutral");

    expect(formatWakePrecisionRecallLabel(summary.score)).toBe("82% / 91%");
    expect(formatWakeVerdictsLabel(summary.score)).toBe("13 / 3 / 4 / 5");
    expect(formatWakeCostPairLabel(summary.config)).toBe("1.5 / 4");
    expect(formatWakeAskLabel(summary.config)).toBe("Ask outcome (act 80%, ask 35%)");
    expect(formatWakeForgettingLabel(summary.config)).toBe("Forgetting & CUSUM (7d · 4.5 nats)");
    expect(formatWakeForgettingLabel({ ...summary.config, forgetting: false })).toBe("Forgetting & CUSUM (off)");

    expect(formatWakeAlwaysKinds(["mention", "approval"])).toBe("mention, approval");
    expect(parseWakeAlwaysKinds(" mention , , approval ,  alert ")).toEqual(["mention", "approval", "alert"]);
    expect(parseWakeAlwaysKinds("  ,  ")).toEqual([]);

    expect(formatWakeFitSamplesLabel(fit)).toBe("25 / 20 samples");
    expect(formatWakeFitLossLabel(fit)).toBe("loss 10.00 → 8.00");

    expect(getWakeReceiptOutcomeTone("replied")).toBe("success");
    expect(getWakeReceiptOutcomeTone("no_reply")).toBe("neutral");
    expect(getWakeReceiptOutcomeTone(null)).toBe("neutral");
    expect(getWakeReceiptOutcomeTone(undefined)).toBe("neutral");
  });
});

describe("store", () => {
  it("uses the default { days: 7 } query and deduplicates concurrent in-flight refreshes", async () => {
    const firstDeferred = deferred<WakeSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    expect(DEFAULT_WAKE_SUMMARY_QUERY).toEqual({ days: 7 });
    const store = createWakeSummaryStore(() => http);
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
    expect(get).toHaveBeenCalledWith("/api/plugins/wake/summary", { query: { days: 7 } });

    const summary = makeSummary();
    firstDeferred.resolve(summary);
    await p1;

    expect(store.getSnapshot()).toEqual({ summary, loading: false, error: null });
    expect(store.shouldFetch(http)).toBe(false);
    expect(listener).toHaveBeenCalledTimes(2);
    unsub();
  });

  it("supports custom default queries and invalidates stale in-flight fetches on queryOverride", async () => {
    const firstDeferred = deferred<WakeSummaryResponse>();
    const secondDeferred = deferred<WakeSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise).mockReturnValueOnce(secondDeferred.promise);

    const store = createWakeSummaryStore(() => http, { days: 14 });
    const p1 = store.refresh();
    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/wake/summary", { query: { days: 14 } });

    expect(store.shouldFetch(http, { days: 30 })).toBe(true);
    const p2 = store.refresh(http, undefined, { days: 30 });
    expect(p2).not.toBe(p1);
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/wake/summary", { query: { days: 30 } });

    const summary30 = makeSummary({ days: 30, receipts: 90 });
    secondDeferred.resolve(summary30);
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: summary30, loading: false, error: null });

    firstDeferred.resolve(makeSummary({ days: 14, receipts: 12 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: summary30, loading: false, error: null });
  });

  it("is a no-op when no HTTP client is available", async () => {
    const store = createWakeSummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<WakeSummaryResponse>();
    const clientBDeferred = deferred<WakeSummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createWakeSummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ receipts: 99 });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.receipts).toBe(99);

    clientADeferred.resolve(makeSummary({ receipts: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably and clones alwaysWakeKinds", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createWakeSummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, mode: "off" });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const kinds = ["mention", "incident"];
    const nextConfig: WakeConfigView = { ...initial.config, mode: "shadow", alwaysWakeKinds: kinds };
    store.setConfig(nextConfig);
    kinds.push("mutated");

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config.mode).toBe("shadow");
    expect(store.getSnapshot().summary?.config.alwaysWakeKinds).toEqual(["mention", "incident"]);
    expect(previousSummary?.config.mode).toBe("active");
    expect(previousSummary?.config.alwaysWakeKinds).toEqual(["mention", "approval"]);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createWakeSummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Wake summary" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<WakeSummaryResponse>();
    const second = deferred<WakeSummaryResponse>();
    const third = deferred<WakeSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createWakeSummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ receipts: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ receipts: 777 });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createWakeExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on wake events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ receipts: 10 });
    const summary2 = makeSummary({ receipts: 20 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createWakeSummaryStore();
    const slotComponent = { name: "WakeSettings" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createWakeExtension({
      manifest: {
        uiSlots: [{ slot: "settings_panel", slotId: "wake-settings", title: "Wake", priority: 50 }],
      },
      store,
      slots: [
        {
          slotId: "wake-settings",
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
    expect(resolvedSlots[0]?.declaration.slotId).toBe("wake-settings");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: WAKE_PLUGIN_ID, topic: "wake_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(get).toHaveBeenCalledWith("/api/plugins/wake/summary", { query: { days: 7 } });
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: WAKE_PLUGIN_ID, topic: "wake_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(WAKE_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: WAKE_PLUGIN_ID, topic: "wake_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createWakeSummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createWakeExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: WAKE_PLUGIN_ID, topic: "wake_updated" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary);
  });
});
