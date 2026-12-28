import type {
  MemoryConceptLinkView,
  MemoryConfigView,
  MemoryCueView,
  MemoryGraphResponse,
  MemoryGroundingResponse,
  MemoryObservationsResponse,
  MemoryProfileResponse,
  MemoryRecallSearchResponse,
  MemoryRetentionResponse,
  MemoryRetentionReviewResponse,
  MemoryRevisionReceiptView,
  MemoryRevisionsResponse,
  MemorySummaryResponse,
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
  MEMORY_PLUGIN_ID,
  createMemoryClient,
  createMemoryExtension,
  createMemoryManifest,
  createMemorySummaryStore,
  filterVisibleMemoryCues,
  formatMemoryActiveCuesKpi,
  formatMemoryCueSubtitle,
  formatMemoryFactsKpi,
  formatMemoryGroundingStatusLabel,
  formatMemoryLearningKpi,
  formatMemoryOpenConflictsLabel,
  formatMemoryPercent,
  formatMemoryRetentionAlertLabel,
  formatMemoryRetentionMetricsLabel,
  formatMemoryRetentionReviewSummary,
  formatMemorySidebarEmptyLabel,
  getMemoryStatusTone,
  hasMemoryCognitionAlerts,
} from "./index";

function makeCue(overrides?: Partial<MemoryCueView>): MemoryCueView {
  return {
    cueId: "cue-1",
    title: "Release checklist",
    content: "Always check migrations.",
    source: "manual",
    includeInContext: true,
    priority: 1,
    factId: null,
    roomId: null,
    spaceId: null,
    shared: false,
    createdAt: 1000,
    updatedAt: 1000,
    ...overrides,
  };
}

function makeSummary(overrides?: Partial<MemorySummaryResponse>): MemorySummaryResponse {
  return {
    pluginId: MEMORY_PLUGIN_ID,
    config: {
      turnContextEnabled: true,
      afterTurnLearningEnabled: true,
      signalObservationEnabled: true,
      autoMatchFacts: true,
      autoMatchEpisodes: true,
      contextTokenBudget: 600,
    },
    facts: {
      confirmed: 12,
      hidden: 1,
      pending: 2,
      pinned: 3,
      sensitive: 0,
      superseded: 1,
      tombstones: 0,
      total: 15,
    },
    learning: {
      activeTrials: 2,
      lessons: 4,
      recentCorrections: 1,
      untriagedCandidates: 0,
    },
    recall: {
      embeddedDocs: 40,
      embedModel: "text-embed",
      hasEmbedder: true,
      indexedDocs: 50,
    },
    profile: {
      day: "2026-12-28",
      eligibleFacts: 12,
      estimatedTokens: 180,
      markdown: "# Profile",
    },
    cognition: {
      activeClaims: 10,
      contestedClaims: 1,
      groundingReceipts: 8,
      heldClaims: 0,
      lowTrustFacts: 1,
      openConflicts: 1,
      rejectedByEntrenchment: 0,
      revisionReceipts: 3,
      supersededClaims: 1,
    },
    mnemonic: {
      belowThresholdItems: 2,
      concepts: 6,
      dueItems: 3,
      hasPrerequisiteCycle: false,
      links: 5,
      retentionItems: 9,
      reviewsRecorded: 14,
    },
    activeCues: [makeCue()],
    cuesCount: 1,
    contextFramesServed: 7,
    episodesPushed: 2,
    observationsCount: 4,
    recentObservations: [],
    searchesObserved: 3,
    signalEventsObserved: 5,
    taskEventsObserved: 2,
    turnsObserved: 11,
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
  it("produces a valid default Memory manifest and merges overrides without mutating defaults", () => {
    const manifest = createMemoryManifest();
    expect(manifest).toEqual({
      id: "memory",
      name: "Memory",
      version: "0.1.0",
      description: "Long-term facts, pinned memory cues, recall search, grounding/revisions, concept graph, and FSRS-5 retention.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createMemoryManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      dependsOn: ["settings"],
      uiSlots: [{ slot: "settings_panel", slotId: "memory-settings", title: "Memory", priority: 50 }],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.platforms).toEqual(["desktop"]);
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(createMemoryManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createMemoryManifest().defaultEnabled).toBe(true);
  });
});

describe("api", () => {
  it("calls all 13 canonical /api/plugins/memory/* routes with clean query stripping, AbortSignal forwarding, and itemId encoding", async () => {
    const summary = makeSummary();
    const profile: MemoryProfileResponse = {
      day: "2026-12-28",
      eligibleFacts: 12,
      estimatedTokens: 180,
      profileMarkdown: "# Profile",
      projectSlice: "",
      promptSection: "## Memory",
      snapshotId: null,
    };
    const updatedConfig: MemoryConfigView = { ...summary.config, autoMatchFacts: false };
    const recall: MemoryRecallSearchResponse = {
      embedded: 1,
      hits: [],
      indexed: 10,
      latencyMs: 4,
      meaning: true,
      query: "raft",
    };
    const observations: MemoryObservationsResponse = { observations: [] };
    const grounding: MemoryGroundingResponse = { receipts: [], total: 0 };
    const revisions: MemoryRevisionsResponse = { openConflicts: [], receipts: [], total: 0 };
    const resolved: MemoryRevisionReceiptView = {
      at: 1000,
      authority: "owner",
      claimId: "c1",
      conflictId: "cf1",
      outcome: "conflict_resolved",
      reason: "owner chose c1",
      receiptId: "r1",
      slotKey: "pref.editor",
      sourceRef: "msg:1",
      speaker: "owner",
      supersededIds: [],
    };
    const graph: MemoryGraphResponse = {
      hasPrerequisiteCycle: false,
      links: [],
      nodes: [],
      spaceId: 2,
    };
    const link: MemoryConceptLinkView = {
      createdAt: 1000,
      fromConceptId: "a",
      kind: "requires",
      scopeId: "space:2",
      shared: false,
      spaceId: 2,
      toConceptId: "b",
      updatedAt: 1000,
      weight: 1,
    };
    const retention: MemoryRetentionResponse = {
      belowThresholdCount: 0,
      dueCount: 0,
      items: [],
      total: 0,
    };
    const review: MemoryRetentionReviewResponse = {
      elapsedDays: 2,
      item: {
        belowThreshold: false,
        health: "solid",
        ignoreCount: 0,
        itemId: "fact/a b?c#d",
        lapses: 0,
        manualBoostCount: 0,
        overdueDays: 0,
        priorityFloor: 0.7,
        reviewCount: 1,
        scopeId: "global",
        shared: false,
        title: "Raft",
      },
      nextIntervalDays: 4.5,
      outcome: "good",
      rating: "good",
      retrievabilityBefore: 0.85,
      reviewedAt: 2000,
      reviewId: "rev-1",
    };

    const { http, get, post } = makeMockHttp();
    get
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(profile)
      .mockResolvedValueOnce(profile)
      .mockResolvedValueOnce(observations)
      .mockResolvedValueOnce(observations)
      .mockResolvedValueOnce(grounding)
      .mockResolvedValueOnce(revisions)
      .mockResolvedValueOnce(graph)
      .mockResolvedValueOnce(retention);
    post
      .mockResolvedValueOnce(updatedConfig)
      .mockResolvedValueOnce(recall)
      .mockResolvedValueOnce(recall)
      .mockResolvedValueOnce(summary)
      .mockResolvedValueOnce(resolved)
      .mockResolvedValueOnce(link)
      .mockResolvedValueOnce(review);

    const client = createMemoryClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary(controller.signal)).resolves.toEqual(summary);
    await expect(client.getProfile({ spaceId: undefined, persistSnapshot: undefined })).resolves.toEqual(profile);
    await expect(client.getProfile({ spaceId: 2, persistSnapshot: false, project: undefined }, controller.signal)).resolves.toEqual(
      profile,
    );
    await expect(client.getObservations()).resolves.toEqual(observations);
    await expect(client.getObservations({ kind: "correction", limit: 10 }, controller.signal)).resolves.toEqual(observations);
    await expect(client.getGrounding({ status: "grounded", limit: 30, factId: undefined })).resolves.toEqual(grounding);
    await expect(client.getRevisions({ outcome: "contested", limit: 20 })).resolves.toEqual(revisions);
    await expect(client.getGraph({ spaceId: 2, conceptId: "systems/raft", maxHops: 2 })).resolves.toEqual(graph);
    await expect(client.getRetention({ spaceId: 2, belowThreshold: true, health: "due", limit: 50 })).resolves.toEqual(retention);

    await expect(client.updateConfig({ autoMatchFacts: false })).resolves.toEqual(updatedConfig);
    await expect(client.searchRecall({ query: "raft", limit: 5 })).resolves.toEqual(recall);
    await expect(client.searchRecall({ query: "raft" }, controller.signal)).resolves.toEqual(recall);
    await expect(client.mutateCue({ action: "pin", title: "Note", content: "Body" })).resolves.toEqual(summary);
    await expect(client.resolveConflict({ conflictId: "cf1", winningClaimId: "c1" })).resolves.toEqual(resolved);
    await expect(client.upsertGraphLink({ fromConceptId: "a", toConceptId: "b", kind: "requires", weight: 1 })).resolves.toEqual(link);
    await expect(client.reviewRetention("fact/a b?c#d", { outcome: "good", spaceId: 2 })).resolves.toEqual(review);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/memory/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/memory/summary", { signal: controller.signal });
    expect(get).toHaveBeenNthCalledWith(3, "/api/plugins/memory/profile");
    expect(get).toHaveBeenNthCalledWith(4, "/api/plugins/memory/profile", {
      query: { spaceId: 2, persistSnapshot: false },
      signal: controller.signal,
    });
    expect(get).toHaveBeenNthCalledWith(5, "/api/plugins/memory/observations");
    expect(get).toHaveBeenNthCalledWith(6, "/api/plugins/memory/observations", {
      query: { kind: "correction", limit: 10 },
      signal: controller.signal,
    });
    expect(get).toHaveBeenNthCalledWith(7, "/api/plugins/memory/grounding", {
      query: { status: "grounded", limit: 30 },
    });
    expect(get).toHaveBeenNthCalledWith(8, "/api/plugins/memory/revisions", {
      query: { outcome: "contested", limit: 20 },
    });
    expect(get).toHaveBeenNthCalledWith(9, "/api/plugins/memory/graph", {
      query: { spaceId: 2, conceptId: "systems/raft", maxHops: 2 },
    });
    expect(get).toHaveBeenNthCalledWith(10, "/api/plugins/memory/retention", {
      query: { spaceId: 2, belowThreshold: true, health: "due", limit: 50 },
    });

    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/memory/config", { autoMatchFacts: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/memory/search", { query: "raft", limit: 5 });
    expect(post).toHaveBeenNthCalledWith(3, "/api/plugins/memory/search", { query: "raft" }, { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(4, "/api/plugins/memory/cues", { action: "pin", title: "Note", content: "Body" });
    expect(post).toHaveBeenNthCalledWith(5, "/api/plugins/memory/conflicts/resolve", { conflictId: "cf1", winningClaimId: "c1" });
    expect(post).toHaveBeenNthCalledWith(6, "/api/plugins/memory/graph/links", {
      fromConceptId: "a",
      toConceptId: "b",
      kind: "requires",
      weight: 1,
    });
    expect(post).toHaveBeenNthCalledWith(7, "/api/plugins/memory/retention/fact%2Fa%20b%3Fc%23d/review", {
      outcome: "good",
      spaceId: 2,
    });
  });
});

describe("model", () => {
  it("formats KPIs, cues, alerts, and sidebar empty states", () => {
    expect(formatMemoryFactsKpi({ confirmed: 12, total: 15 })).toBe("12 / 15");
    expect(formatMemoryLearningKpi({ lessons: 4, activeTrials: 2 })).toBe("4 + 2");
    expect(formatMemoryActiveCuesKpi({ cuesCount: 3, contextFramesServed: 9 })).toBe("3 (9 served)");

    const cues = [
      makeCue({ cueId: "global", spaceId: null, includeInContext: true }),
      makeCue({ cueId: "same-space", spaceId: 2, includeInContext: true }),
      makeCue({ cueId: "other-space", spaceId: 3, includeInContext: true }),
      makeCue({ cueId: "shared-other", spaceId: 3, shared: true, includeInContext: true }),
      makeCue({ cueId: "excluded", spaceId: 2, includeInContext: false }),
    ];
    expect(filterVisibleMemoryCues(cues, 2).map((c) => c.cueId)).toEqual(["global", "same-space", "shared-other"]);

    expect(formatMemoryCueSubtitle({ factId: "f-1", roomId: 5 })).toBe("fact: f-1");
    expect(formatMemoryCueSubtitle({ factId: null, roomId: 5 })).toBe("room #5");
    expect(formatMemoryCueSubtitle({ factId: null, roomId: null })).toBe("all rooms");

    expect(formatMemoryOpenConflictsLabel(1)).toBe("1 open conflict");
    expect(formatMemoryOpenConflictsLabel(3)).toBe("3 open conflicts");
    expect(formatMemoryRetentionAlertLabel({ dueItems: 2, belowThresholdItems: 4 })).toBe("2 due · 4 fading");

    expect(hasMemoryCognitionAlerts(null)).toBe(false);
    expect(hasMemoryCognitionAlerts(makeSummary())).toBe(true);
    expect(
      hasMemoryCognitionAlerts(
        makeSummary({
          cognition: { ...makeSummary().cognition!, openConflicts: 0 },
          mnemonic: { ...makeSummary().mnemonic!, dueItems: 0, belowThresholdItems: 0 },
          facts: { ...makeSummary().facts, superseded: 0 },
        }),
      ),
    ).toBe(false);

    expect(formatMemorySidebarEmptyLabel(null)).toBe("Checking memory…");
    expect(formatMemorySidebarEmptyLabel({ facts: { ...makeSummary().facts, confirmed: 4 } })).toBe("4 remembered facts · no pinned cues");
    expect(formatMemorySidebarEmptyLabel({ facts: { ...makeSummary().facts, confirmed: 0 } })).toBe("No pinned memory cues yet.");
  });

  it("maps grounding statuses, percentages, and FSRS-5 retention metrics", () => {
    expect(getMemoryStatusTone("grounded")).toBe("success");
    expect(getMemoryStatusTone("solid")).toBe("success");
    expect(getMemoryStatusTone("conflict_resolved")).toBe("success");
    expect(getMemoryStatusTone("reinforced")).toBe("success");
    expect(getMemoryStatusTone("low_trust")).toBe("warn");
    expect(getMemoryStatusTone("fading")).toBe("warn");
    expect(getMemoryStatusTone("due")).toBe("warn");
    expect(getMemoryStatusTone("contested")).toBe("warn");
    expect(getMemoryStatusTone("superseded")).toBe("warn");
    expect(getMemoryStatusTone("ungrounded")).toBe("danger");
    expect(getMemoryStatusTone("rejected_by_entrenchment")).toBe("danger");
    expect(getMemoryStatusTone("new")).toBe("neutral");

    expect(formatMemoryPercent(0.846)).toBe("85%");
    expect(formatMemoryPercent(null)).toBe("—");
    expect(formatMemoryPercent(Number.NaN)).toBe("—");

    expect(formatMemoryGroundingStatusLabel("grounded")).toBe("Grounded");
    expect(formatMemoryGroundingStatusLabel("low_trust")).toBe("Low trust");
    expect(formatMemoryGroundingStatusLabel("ungrounded")).toBe("Ungrounded");
    expect(formatMemoryGroundingStatusLabel("held")).toBe("Held");
    expect(formatMemoryGroundingStatusLabel("superseded")).toBe("Superseded");
    expect(formatMemoryGroundingStatusLabel("contested")).toBe("Contested");
    expect(formatMemoryGroundingStatusLabel("custom_state")).toBe("custom state");
    expect(formatMemoryGroundingStatusLabel("___")).toBe("Unknown");

    expect(formatMemoryRetentionMetricsLabel({ retrievability: 0.72, priorityFloor: 0.8, stabilityDays: 12.34, difficulty: 5.67 })).toBe(
      "R 72% / floor 80% · S 12.3d · D 5.7",
    );
    expect(formatMemoryRetentionMetricsLabel({ retrievability: null, priorityFloor: 0.6, stabilityDays: null, difficulty: null })).toBe(
      "R — / floor 60%",
    );

    expect(formatMemoryRetentionReviewSummary({ reviewCount: 4, lapses: 1, overdueDays: 2.25 })).toBe("4 rev · 1 lapses · 2.3d overdue");
    expect(formatMemoryRetentionReviewSummary({ reviewCount: 0, lapses: 0, overdueDays: 0 })).toBe("0 rev · 0 lapses");
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<MemorySummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createMemorySummaryStore(() => http);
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
    const store = createMemorySummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<MemorySummaryResponse>();
    const clientBDeferred = deferred<MemorySummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createMemorySummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ cuesCount: 9 });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.cuesCount).toBe(9);

    clientADeferred.resolve(makeSummary({ cuesCount: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createMemorySummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, contextTokenBudget: 900 });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const nextConfig: MemoryConfigView = { ...initial.config, contextTokenBudget: 900, autoMatchFacts: false };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config).toEqual(nextConfig);
    expect(previousSummary?.config.contextTokenBudget).toBe(600);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createMemorySummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Memory summary" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<MemorySummaryResponse>();
    const second = deferred<MemorySummaryResponse>();
    const third = deferred<MemorySummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createMemorySummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ cuesCount: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ cuesCount: 7 });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createMemoryExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on memory events, ignores other plugins, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ cuesCount: 2 });
    const summary2 = makeSummary({ cuesCount: 5 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createMemorySummaryStore();
    const slotComponent = { name: "MemorySidebar" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createMemoryExtension({
      manifest: {
        uiSlots: [{ slot: "sidebar_section", slotId: "memory-sidebar", title: "Memory Cues", priority: 45 }],
      },
      store,
      slots: [
        {
          slotId: "memory-sidebar",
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
    expect(resolvedSlots[0]?.declaration.slotId).toBe("memory-sidebar");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "briefings", topic: "briefings_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: MEMORY_PLUGIN_ID, topic: "memory_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: MEMORY_PLUGIN_ID, topic: "memory_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(MEMORY_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: MEMORY_PLUGIN_ID, topic: "memory_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createMemorySummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createMemoryExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: MEMORY_PLUGIN_ID, topic: "memory_updated" })).toBe(1);
    await flushMicrotasks();
    expect(defaultHttp.get).not.toHaveBeenCalled();
    expect(customHttp.get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary);
  });
});
