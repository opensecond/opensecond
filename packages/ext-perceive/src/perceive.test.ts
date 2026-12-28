import type {
  PerceiveAnalyzeRequest,
  PerceiveAnalyzeResponse,
  PerceiveCalibrationReloadResponse,
  PerceiveConfigUpdateRequest,
  PerceiveConfigView,
  PerceiveDecisionsResponse,
  PerceiveFeedbackRequest,
  PerceiveFeedbackResponse,
  PerceiveGrammarResponse,
  PerceiveProbeResponse,
  PerceiveSummaryResponse,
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
  PERCEIVE_PLUGIN_ID,
  PERCEIVE_VIEW_ACTIONS,
  buildPerceiveReloadRequest,
  buildPerceiveSettingsView,
  createPerceiveClient,
  createPerceiveDeclarativeViewProvider,
  createPerceiveExtension,
  createPerceiveManifest,
  createPerceiveSummaryStore,
  formatPerceiveClaimsRatioLabel,
  formatPerceiveCutoffsLabel,
  formatPerceiveDecisionsRatioLabel,
  formatPerceiveGroundingLabel,
  formatPerceiveGroundingPacketsLabel,
  formatPerceiveProbeLatency,
  formatPerceiveShortSha,
  getPerceiveStatusBadges,
  isPerceiveGroundingReady,
} from "./index";

function makeSummary(overrides?: Partial<PerceiveSummaryResponse>): PerceiveSummaryResponse {
  return {
    pluginId: PERCEIVE_PLUGIN_ID,
    config: {
      backend: "local_llama_cpp",
      injectTurnContext: true,
      observeTurns: true,
      modelId: "perceive-1.7b",
      modelVersion: "v2",
      quantization: "Q4_K_M",
      localEndpointUrl: "http://127.0.0.1:8080",
      inferenceTimeoutMs: 2500,
      maxContextTokens: 240,
    },
    backend: {
      kind: "local_llama_cpp",
      label: "local llama-server (127.0.0.1)",
      configured: true,
      reachable: true,
      detail: "HTTP 200 from 127.0.0.1",
    },
    calibration: {
      loaded: true,
      source: "calibration.json",
      calibrationPath: "./calibration.json",
      tauLow: 0.36,
      tauHigh: 0.88,
      targetRiskAlpha: 0.05,
      calibrationN: 512,
      plattSlope: 5.2,
      plattIntercept: -2.4,
      plattL2Reg: 0.01,
      minMutationMargin: 0.75,
      confidenceFeature: "decision_composite",
      onlineUpdates: 1,
    },
    artifact: {
      weightsBundled: false,
      recommendedModelId: "perceive-1.7b",
      recommendedModelVersion: "v2",
      recommendedQuantizations: ["Q4_K_M", "Q8_0"],
      verified: true,
      manifestLoaded: true,
    },
    grounding: {
      active: true,
      consumers: ["memory"],
      packetsEmitted: 4,
      packetsDelivered: 4,
    },
    telemetry: {
      totalDecisions: 4,
      acceptedLocal: 3,
      escalated: 1,
      abstained: 0,
      mutatedClaims: 2,
      quarantinedClaims: 1,
      saturationWarnings: 0,
      backendFailures: 0,
      feedbackUpdates: 1,
    },
    storedDecisionsCount: 4,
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
  it("produces a valid default Perceive manifest and merges overrides without mutating defaults", () => {
    const manifest = createPerceiveManifest();
    expect(manifest).toEqual({
      id: "perceive",
      name: "Perceive",
      version: "0.1.0",
      description: "Calibrated dual-track conversational perception, grounding status, backend probing, and calibration controls.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
      activationEvents: ["onSlot:settings_panel"],
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createPerceiveManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      uiSlots: [{ slot: "settings_panel", slotId: "perceive-settings", title: "Perceive", priority: 55 }],
      activationEvents: ["onEvent:perceive.updated"],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.activationEvents).toEqual(["onEvent:perceive.updated"]);

    const clearedEvents = createPerceiveManifest({ activationEvents: [] });
    expect(() => validateClientManifest(clearedEvents)).not.toThrow();
    expect(clearedEvents.activationEvents).toEqual([]);

    expect(createPerceiveManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createPerceiveManifest().defaultEnabled).toBe(true);
    expect(createPerceiveManifest().activationEvents).toEqual(["onSlot:settings_panel"]);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods, URL paths, query parameters, and abort signals", async () => {
    const summary = makeSummary();
    const updatedConfig: PerceiveConfigView = { ...summary.config, observeTurns: false };
    const probe: PerceiveProbeResponse = {
      artifactVerified: true,
      backend: summary.backend,
      calibrationLoaded: true,
      checkedAt: 1_760_000_000,
      groundingActive: true,
    };
    const reload: PerceiveCalibrationReloadResponse = {
      artifact: summary.artifact,
      calibration: summary.calibration,
      grounding: summary.grounding,
      onlinePlattReset: true,
      reloaded: true,
    };
    const decisions: PerceiveDecisionsResponse = { decisions: [] };
    const analyzeReq: PerceiveAnalyzeRequest = { text: "Hello", roomId: 1 };
    const analyzeRes: PerceiveAnalyzeResponse = {
      acceptedClaims: [],
      decision: {
        calibratedConfidence: 0.91,
        cascadeAction: "accept_local",
        createdAt: 1_760_000_000,
        decisionId: "dec:1",
        envelopeId: "env:1",
        mutatedClaims: 0,
        mutationGateMargin: 0.82,
        quarantinedClaims: 0,
        rawConfidenceScore: 0.9,
        requiresEscalation: false,
        saturated: false,
        scope: "room:1",
        socialTone: "neutral",
        summaryNotes: "greeting",
      },
      gbnfConstrained: true,
      modelId: "perceive-1.7b",
      wakeCategory: "low",
    };
    const feedbackReq: PerceiveFeedbackRequest = { decisionId: "dec:1", roomId: 1, wasCorrect: true };
    const feedbackRes: PerceiveFeedbackResponse = {
      decisionId: "dec:1",
      feedbackCount: 2,
      plattIntercept: -2.3,
      plattSlope: 5.1,
      scope: "room:1",
      wasCorrect: true,
    };
    const grammar: PerceiveGrammarResponse = {
      gbnfGrammar: "root ::= {}",
      jsonSchema: { type: "object" },
      recommendedModelId: "perceive-1.7b",
      recommendedModelVersion: "v2",
      recommendedQuantizations: ["Q4_K_M"],
      schemaVersion: 1,
      weightsBundled: false,
    };

    const { http, get, post } = makeMockHttp();
    get
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(probe)
      .mockResolvedValueOnce(probe)
      .mockResolvedValueOnce(decisions)
      .mockResolvedValueOnce(decisions)
      .mockResolvedValueOnce(decisions)
      .mockResolvedValueOnce(grammar)
      .mockResolvedValueOnce(grammar);
    post
      .mockResolvedValueOnce(updatedConfig)
      .mockResolvedValueOnce(reload)
      .mockResolvedValueOnce(reload)
      .mockResolvedValueOnce(analyzeRes)
      .mockResolvedValueOnce(feedbackRes);

    const client = createPerceiveClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary(controller.signal)).resolves.toEqual(summary);
    await expect(client.updateConfig({ observeTurns: false })).resolves.toEqual(updatedConfig);
    await expect(client.probe()).resolves.toEqual(probe);
    await expect(client.probe(controller.signal)).resolves.toEqual(probe);
    await expect(client.reloadCalibration()).resolves.toEqual(reload);
    await expect(client.reloadCalibration({ resetOnlinePlatt: true })).resolves.toEqual(reload);
    await expect(client.getDecisions()).resolves.toEqual(decisions);
    await expect(client.getDecisions({ roomId: 2, limit: 10 })).resolves.toEqual(decisions);
    await expect(client.getDecisions({ limit: 5 }, controller.signal)).resolves.toEqual(decisions);
    await expect(client.analyze(analyzeReq)).resolves.toEqual(analyzeRes);
    await expect(client.submitFeedback(feedbackReq)).resolves.toEqual(feedbackRes);
    await expect(client.getGrammar()).resolves.toEqual(grammar);
    await expect(client.getGrammar(controller.signal)).resolves.toEqual(grammar);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/perceive/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/perceive/summary", { signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(3, "/api/plugins/perceive/probe");
    expect(get).toHaveBeenNthCalledWith(4, "/api/plugins/perceive/probe", { signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(5, "/api/plugins/perceive/decisions");
    expect(get).toHaveBeenNthCalledWith(6, "/api/plugins/perceive/decisions", { query: { roomId: 2, limit: 10 } });
    expect(get).toHaveBeenNthCalledWith(7, "/api/plugins/perceive/decisions", { query: { limit: 5 }, signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(8, "/api/plugins/perceive/grammar");
    expect(get).toHaveBeenNthCalledWith(9, "/api/plugins/perceive/grammar", { signal: controller.signal });

    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/perceive/config", { observeTurns: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/perceive/calibration/reload", {});
    expect(post).toHaveBeenNthCalledWith(3, "/api/plugins/perceive/calibration/reload", { resetOnlinePlatt: true });
    expect(post).toHaveBeenNthCalledWith(4, "/api/plugins/perceive/analyze", analyzeReq);
    expect(post).toHaveBeenNthCalledWith(5, "/api/plugins/perceive/feedback", feedbackReq);
  });
});

describe("model", () => {
  it("formats cutoffs, ratios, grounding status, SHA digests, and probe latencies", () => {
    const summary = makeSummary();
    expect(formatPerceiveCutoffsLabel(summary.calibration)).toBe("0.36 / 0.88");
    expect(formatPerceiveDecisionsRatioLabel(summary.telemetry)).toBe("3 / 1");
    expect(formatPerceiveClaimsRatioLabel(summary.telemetry)).toBe("2 / 1");
    expect(formatPerceiveGroundingLabel({ active: true })).toBe("Chat grounding: Active");
    expect(formatPerceiveGroundingLabel({ active: false })).toBe("Chat grounding: Inactive");
    expect(formatPerceiveGroundingPacketsLabel(summary.grounding)).toBe("4 emitted / 4 delivered");

    expect(formatPerceiveShortSha("  abcdef0123456789  ")).toBe("abcdef012345");
    expect(formatPerceiveShortSha("abcdef0123456789", 8)).toBe("abcdef01");
    expect(formatPerceiveShortSha("   ")).toBeNull();
    expect(formatPerceiveShortSha(null)).toBeNull();
    expect(formatPerceiveShortSha(undefined)).toBeNull();

    expect(formatPerceiveProbeLatency(12.34)).toBe("12.3 ms");
    expect(formatPerceiveProbeLatency(0)).toBe("0.0 ms");
    expect(formatPerceiveProbeLatency(Number.NaN)).toBeNull();
    expect(formatPerceiveProbeLatency(null)).toBeNull();
  });

  it("derives status badges and grounding readiness", () => {
    const ready = makeSummary();
    expect(getPerceiveStatusBadges(ready)).toEqual([
      { key: "mode", label: "local_llama_cpp", tone: "accent" },
      { key: "cal", label: "calibration.json", tone: "success" },
      { key: "sha", label: "SHA-256 verified", tone: "success" },
      { key: "w", label: "No bundled weights", tone: "neutral" },
    ]);
    expect(isPerceiveGroundingReady(ready)).toBe(true);

    const disabled = makeSummary({
      backend: { ...ready.backend, kind: "disabled", configured: false },
      calibration: { ...ready.calibration, loaded: false },
      artifact: { ...ready.artifact, verified: false },
      grounding: { ...ready.grounding, active: false },
    });
    expect(getPerceiveStatusBadges(disabled)).toEqual([
      { key: "mode", label: "disabled", tone: "neutral" },
      { key: "cal", label: "Default cutoffs", tone: "neutral" },
      { key: "sha", label: "Weights unverified", tone: "neutral" },
      { key: "w", label: "No bundled weights", tone: "neutral" },
    ]);
    expect(isPerceiveGroundingReady(disabled)).toBe(false);
  });

  it("builds calibration reload requests omitting blank fields", () => {
    expect(buildPerceiveReloadRequest({})).toEqual({ resetOnlinePlatt: false });
    expect(
      buildPerceiveReloadRequest({
        manifestPath: "  /m.json  ",
        calibrationPath: "   ",
        modelPath: "/model.gguf",
        expectedSha256: " deadbeef ",
        resetOnlinePlatt: true,
      }),
    ).toEqual({
      manifestPath: "/m.json",
      modelPath: "/model.gguf",
      expectedSha256: "deadbeef",
      resetOnlinePlatt: true,
    });
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<PerceiveSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createPerceiveSummaryStore(() => http);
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
    const store = createPerceiveSummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<PerceiveSummaryResponse>();
    const clientBDeferred = deferred<PerceiveSummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createPerceiveSummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ storedDecisionsCount: 99 });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.storedDecisionsCount).toBe(99);

    clientADeferred.resolve(makeSummary({ storedDecisionsCount: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createPerceiveSummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, observeTurns: false });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const nextConfig: PerceiveConfigView = { ...initial.config, observeTurns: false, injectTurnContext: false };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config).toEqual(nextConfig);
    expect(previousSummary?.config.observeTurns).toBe(true);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createPerceiveSummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Perceive summary" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<PerceiveSummaryResponse>();
    const second = deferred<PerceiveSummaryResponse>();
    const third = deferred<PerceiveSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createPerceiveSummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ storedDecisionsCount: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ storedDecisionsCount: 777 });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createPerceiveExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on perceive events, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ storedDecisionsCount: 5 });
    const summary2 = makeSummary({ storedDecisionsCount: 9 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createPerceiveSummaryStore();
    const slotComponent = { name: "PerceiveSettings" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createPerceiveExtension({
      manifest: {
        uiSlots: [{ slot: "settings_panel", slotId: "perceive-settings", title: "Perceive", priority: 55 }],
      },
      store,
      slots: [
        {
          slotId: "perceive-settings",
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
    expect(resolvedSlots[0]?.declaration.slotId).toBe("perceive-settings");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: PERCEIVE_PLUGIN_ID, topic: "perceive_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: PERCEIVE_PLUGIN_ID, topic: "perceive_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(PERCEIVE_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("settings_panel")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: PERCEIVE_PLUGIN_ID, topic: "perceive_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createPerceiveSummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createPerceiveExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: PERCEIVE_PLUGIN_ID, topic: "perceive_updated" })).toBe(1);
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
  it("builds valid JSON-serializable settings views across idle, loading, error, probe, and inactive grounding states", () => {
    expectValidRoundTrip(buildPerceiveSettingsView({ summary: null, loading: false, error: null }));
    expectValidRoundTrip(buildPerceiveSettingsView({ summary: null, loading: true, error: null }));
    expectValidRoundTrip(
      buildPerceiveSettingsView({ summary: null, loading: false, error: "Backend offline", actionError: "Reload rejected" }),
    );

    const summary = makeSummary({
      calibration: { ...makeSummary().calibration, calibrationSha256: "abcdef0123456789" },
      artifact: { ...makeSummary().artifact, manifestVersion: "2.0.0" },
      grounding: { ...makeSummary().grounding, active: false, inactiveReason: "Calibration missing" },
    });
    const probe: PerceiveProbeResponse = {
      artifactVerified: false,
      artifactError: "Checksum mismatch",
      backend: { ...summary.backend, reachable: false, latencyMs: 14.2 },
      calibrationLoaded: false,
      checkedAt: 1_760_000_000,
      groundingActive: false,
    };

    const populatedDoc = expectValidRoundTrip(
      buildPerceiveSettingsView({
        summary,
        loading: false,
        error: null,
        probe,
        reloadForm: { manifestPath: "/m.json", resetOnlinePlatt: true },
      }),
    );
    expect(populatedDoc.id).toBe("perceive.settings");
    expect(populatedDoc.nodes.some((n) => n.kind === "notice" && n.id === "perceive-probe-result" && n.tone === "warn")).toBe(true);
    expect(populatedDoc.nodes.some((n) => n.kind === "section" && n.id === "perceive-grounding")).toBe(true);
    expect(populatedDoc.nodes.some((n) => n.kind === "section" && n.id === "perceive-reload-form")).toBe(true);
  });

  it("memoizes getDocument(), notifies subscribers, manages reloadForm state, and dispatches callbacks", async () => {
    const summary = makeSummary();
    const probe: PerceiveProbeResponse = {
      artifactVerified: true,
      backend: { ...summary.backend, latencyMs: 8.5 },
      calibrationLoaded: true,
      checkedAt: 1_760_000_000,
      groundingActive: true,
    };
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary);

    const store = createPerceiveSummaryStore(() => http);
    const onRefresh = vi.fn<() => Promise<void>>(() => Promise.resolve());
    const onUpdateConfig = vi.fn((patch: PerceiveConfigUpdateRequest): PerceiveConfigView => {
      const base = store.getSnapshot().summary?.config ?? summary.config;
      return {
        ...base,
        injectTurnContext: patch.injectTurnContext ?? base.injectTurnContext,
        observeTurns: patch.observeTurns ?? base.observeTurns,
      };
    });
    const onProbe = vi.fn(() => Promise.resolve(probe));
    const onReloadCalibration = vi.fn<() => Promise<void>>(() => Promise.resolve());

    const provider = createPerceiveDeclarativeViewProvider({
      store,
      onRefresh,
      onUpdateConfig,
      onProbe,
      onReloadCalibration,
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

    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.toggleInjectTurnContext, value: false });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.toggleObserveTurns });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.setManifestPath, value: "  /manifest.json " });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.setCalibrationPath, value: "/cal.json" });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.setModelPath, value: "/model.gguf" });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.setExpectedSha256, value: "deadbeef" });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.toggleResetOnlinePlatt, value: true });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.probeBackend });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.reloadCalibration });
    await provider.onAction?.({ actionId: "unknown_action" });

    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onUpdateConfig).toHaveBeenNthCalledWith(1, { injectTurnContext: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(2, { observeTurns: false });
    expect(onProbe).toHaveBeenCalledTimes(1);
    expect(onReloadCalibration).toHaveBeenCalledWith({
      manifestPath: "/manifest.json",
      calibrationPath: "/cal.json",
      modelPath: "/model.gguf",
      expectedSha256: "deadbeef",
      resetOnlinePlatt: true,
    });
    expect(provider.getDocument().nodes.some((n) => n.kind === "notice" && n.id === "perceive-probe-result")).toBe(true);
    expectValidRoundTrip(provider.getDocument());

    const beforeUnsubCount = listener.mock.calls.length;
    unsub();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(beforeUnsubCount);
  });

  it("handles probe/reload errors and falls back to getHttp client", async () => {
    const summary = makeSummary();
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValueOnce(summary).mockRejectedValueOnce(new Error("Probe boom"));
    post.mockResolvedValueOnce({ ...summary.config, observeTurns: false }).mockResolvedValueOnce({
      artifact: summary.artifact,
      calibration: summary.calibration,
      grounding: summary.grounding,
      onlinePlattReset: false,
      reloaded: true,
    });
    get.mockResolvedValueOnce(summary);

    const store = createPerceiveSummaryStore();
    const provider = createPerceiveDeclarativeViewProvider({ store, getHttp: () => http });

    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.toggleObserveTurns, value: false });
    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.probeBackend });

    expect(
      provider.getDocument().nodes.some((n) => n.kind === "notice" && n.id === "perceive-action-error" && n.body === "Probe boom"),
    ).toBe(true);

    await provider.onAction?.({ actionId: PERCEIVE_VIEW_ACTIONS.reloadCalibration });
    expect(provider.getDocument().nodes.some((n) => n.kind === "notice" && n.id === "perceive-action-error")).toBe(false);
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/perceive/config", { observeTurns: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/perceive/calibration/reload", { resetOnlinePlatt: false });
  });
});
