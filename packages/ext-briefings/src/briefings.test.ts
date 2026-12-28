import type {
  BriefingsConfigUpdateRequest,
  BriefingsConfigView,
  BriefingsDigestResponse,
  BriefingsSummaryResponse,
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
  BRIEFINGS_PLUGIN_ID,
  BRIEFINGS_VIEW_ACTIONS,
  buildBriefingsSettingsView,
  buildBriefingsSidebarView,
  countBriefingsPendingReviews,
  createBriefingsClient,
  createBriefingsDeclarativeViewProvider,
  createBriefingsExtension,
  createBriefingsManifest,
  createBriefingsSummaryStore,
  formatBriefingsActivePrepsLabel,
  formatBriefingsDigestKindLabel,
  formatBriefingsLastNightlyLabel,
  formatBriefingsPrepSubtitle,
  formatBriefingsSidebarStatusLabel,
  hasActiveBriefingsPreps,
} from "./index";

function makeSummary(overrides?: Partial<BriefingsSummaryResponse>): BriefingsSummaryResponse {
  return {
    initialized: true,
    config: {
      contextTokenBudget: 400,
      meetingPrepEnabled: true,
      nightlyReviewEnabled: true,
      reportDigestEnabled: true,
      lastNightlyRunDay: "2026-12-28",
    },
    activePreps: [
      {
        dedupKey: "prep-1",
        meetingTitle: "Roadmap review",
        meetingStart: "2026-12-28T15:00:00Z",
        localTime: "15:00",
        location: "Room A",
        briefText: "Review Q1 goals",
        status: "active",
        taskId: 42,
        peopleCount: 4,
        createdAt: 1000,
        updatedAt: 1000,
      },
    ],
    activePrepsCount: 1,
    totalPrepsCount: 3,
    upcomingMeetingsCount: 2,
    pendingTrialsCount: 1,
    untriagedCandidatesCount: 2,
    pendingFactsCount: 3,
    recentRuns: [],
    recentRunsCount: 0,
    recentSignals: [],
    signalsCount: 0,
    signalEventsObserved: 0,
    taskEventsObserved: 0,
    contextFramesServed: 5,
    reportDigest: {
      recent: [],
      totalNoted: 4,
      totalSuppressed: 1,
      uniquePeers: 2,
    },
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
  it("produces a valid default Briefings manifest and merges overrides without mutating defaults", () => {
    const manifest = createBriefingsManifest();
    expect(manifest).toEqual({
      id: "briefings",
      name: "Briefings",
      version: "0.1.0",
      description: "Scheduled briefings, automatic meeting preps, nightly memory review, and report-mode digests.",
      capabilities: ["ui_slots", "lifecycle", "services", "events"],
      serverManaged: false,
      defaultEnabled: true,
      activationEvents: ["onSlot:settings_panel", "onSlot:sidebar_section"],
    });
    expect(() => validateClientManifest(manifest)).not.toThrow();

    const customized = createBriefingsManifest({
      platforms: ["desktop"],
      capabilities: ["ui_slots", "lifecycle", "services"],
      defaultEnabled: false,
      serverManaged: true,
      dependsOn: ["settings"],
      uiSlots: [{ slot: "settings_panel", slotId: "briefings-settings", title: "Briefings", priority: 50 }],
      activationEvents: ["onEvent:briefings.updated"],
    });
    expect(() => validateClientManifest(customized)).not.toThrow();
    expect(customized.platforms).toEqual(["desktop"]);
    expect(customized.capabilities).toEqual(["ui_slots", "lifecycle", "services"]);
    expect(customized.defaultEnabled).toBe(false);
    expect(customized.serverManaged).toBe(true);
    expect(customized.activationEvents).toEqual(["onEvent:briefings.updated"]);

    const clearedEvents = createBriefingsManifest({ activationEvents: [] });
    expect(() => validateClientManifest(clearedEvents)).not.toThrow();
    expect(clearedEvents.activationEvents).toEqual([]);

    expect(createBriefingsManifest().capabilities).toEqual(["ui_slots", "lifecycle", "services", "events"]);
    expect(createBriefingsManifest().defaultEnabled).toBe(true);
    expect(createBriefingsManifest().activationEvents).toEqual(["onSlot:settings_panel", "onSlot:sidebar_section"]);
  });
});

describe("api", () => {
  it("calls the expected HTTP methods and URL paths", async () => {
    const summary = makeSummary();
    const updatedConfig: BriefingsConfigView = { ...summary.config, meetingPrepEnabled: false };
    const digest: BriefingsDigestResponse = {
      generatedAt: 1234,
      includeInContext: false,
      kind: "morning_brief",
      markdown: "# Morning Brief",
      persisted: true,
      runId: "run-1",
      title: "Morning Brief",
    };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValue(summary);
    post.mockResolvedValueOnce(updatedConfig).mockResolvedValueOnce(digest);

    const client = createBriefingsClient(http);
    const controller = new AbortController();

    await expect(client.getSummary()).resolves.toEqual(summary);
    await expect(client.getSummary(controller.signal)).resolves.toEqual(summary);
    await expect(client.updateConfig({ meetingPrepEnabled: false })).resolves.toEqual(updatedConfig);
    await expect(client.generateDigest({ kind: "morning_brief", persist: true })).resolves.toEqual(digest);

    expect(get).toHaveBeenNthCalledWith(1, "/api/plugins/briefings/summary");
    expect(get).toHaveBeenNthCalledWith(2, "/api/plugins/briefings/summary", { signal: controller.signal });
    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/briefings/config", { meetingPrepEnabled: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/briefings/digests", { kind: "morning_brief", persist: true });
  });
});

describe("model", () => {
  it("computes pending reviews and active preps labels", () => {
    expect(countBriefingsPendingReviews({ pendingTrialsCount: 1, untriagedCandidatesCount: 2, pendingFactsCount: 3 })).toBe(6);
    expect(formatBriefingsActivePrepsLabel({ activePrepsCount: 1, totalPrepsCount: 3 })).toBe("1 / 3");
    expect(formatBriefingsActivePrepsLabel({ activePrepsCount: 0, totalPrepsCount: 0 })).toBe("0 / 0");
  });

  it("formats last nightly run day and digest kind labels", () => {
    expect(formatBriefingsLastNightlyLabel({ lastNightlyRunDay: "2026-12-28" })).toBe("Last nightly: 2026-12-28");
    expect(formatBriefingsLastNightlyLabel({ lastNightlyRunDay: "   " })).toBeNull();
    expect(formatBriefingsLastNightlyLabel({ lastNightlyRunDay: null })).toBeNull();
    expect(formatBriefingsLastNightlyLabel({ lastNightlyRunDay: undefined })).toBeNull();

    expect(formatBriefingsDigestKindLabel("morning_brief")).toBe("Morning brief");
    expect(formatBriefingsDigestKindLabel("evening_wrap")).toBe("Evening wrap");
    expect(formatBriefingsDigestKindLabel("nightly_preview")).toBe("Nightly preview");
    expect(formatBriefingsDigestKindLabel("meeting_prep_preview")).toBe("Meeting prep preview");
    expect(formatBriefingsDigestKindLabel("weekly_digest")).toBe("Weekly digest");
    expect(formatBriefingsDigestKindLabel("report_digest")).toBe("Report digest");
    expect(formatBriefingsDigestKindLabel("custom_brief")).toBe("custom brief");
    expect(formatBriefingsDigestKindLabel("___")).toBe("Digest");
  });

  it("formats prep subtitles and sidebar status labels", () => {
    expect(formatBriefingsPrepSubtitle({ localTime: "15:00", location: "Room A" })).toBe("15:00 · Room A");
    expect(formatBriefingsPrepSubtitle({ localTime: "15:00", location: "  " })).toBe("15:00");
    expect(formatBriefingsPrepSubtitle({ localTime: "15:00", location: null })).toBe("15:00");

    expect(formatBriefingsSidebarStatusLabel(null)).toBe("Checking briefings…");
    expect(formatBriefingsSidebarStatusLabel(undefined)).toBe("Checking briefings…");
    expect(formatBriefingsSidebarStatusLabel({ activePrepsCount: 0 })).toBe("No upcoming meeting briefs scheduled yet.");
    expect(formatBriefingsSidebarStatusLabel({ activePrepsCount: 1 })).toBe("1 active meeting brief");
    expect(formatBriefingsSidebarStatusLabel({ activePrepsCount: 3 })).toBe("3 active meeting briefs");

    expect(hasActiveBriefingsPreps(null)).toBe(false);
    expect(hasActiveBriefingsPreps({ activePreps: [] })).toBe(false);
    expect(hasActiveBriefingsPreps({ activePreps: makeSummary().activePreps })).toBe(true);
  });
});

describe("store", () => {
  it("deduplicates concurrent in-flight refreshes for the same HTTP client", async () => {
    const firstDeferred = deferred<BriefingsSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(firstDeferred.promise);

    const store = createBriefingsSummaryStore(() => http);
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
    const store = createBriefingsSummaryStore();
    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
  });

  it("ignores stale responses after switching HTTP clients", async () => {
    const clientADeferred = deferred<BriefingsSummaryResponse>();
    const clientBDeferred = deferred<BriefingsSummaryResponse>();
    const clientA = makeMockHttp();
    const clientB = makeMockHttp();
    clientA.get.mockReturnValueOnce(clientADeferred.promise);
    clientB.get.mockReturnValueOnce(clientBDeferred.promise);

    const store = createBriefingsSummaryStore();
    const refreshA = store.refresh(clientA.http);
    expect(store.shouldFetch(clientB.http)).toBe(true);
    const refreshB = store.refresh(clientB.http);

    const summaryB = makeSummary({ upcomingMeetingsCount: 9 });
    clientBDeferred.resolve(summaryB);
    await refreshB;
    expect(store.getSnapshot().summary?.upcomingMeetingsCount).toBe(9);

    clientADeferred.resolve(makeSummary({ upcomingMeetingsCount: 1 }));
    await refreshA;
    expect(store.getSnapshot()).toEqual({ summary: summaryB, loading: false, error: null });
  });

  it("updates config immutably when loaded and is a no-op when unloaded", async () => {
    const initial = makeSummary();
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(initial);

    const store = createBriefingsSummaryStore(() => http);
    const listener = vi.fn();
    store.subscribe(listener);

    store.setConfig({ ...initial.config, contextTokenBudget: 600 });
    expect(listener).not.toHaveBeenCalled();

    await store.refresh();
    const previousSummary = store.getSnapshot().summary;
    const nextConfig: BriefingsConfigView = { ...initial.config, contextTokenBudget: 600, reportDigestEnabled: false };
    store.setConfig(nextConfig);

    expect(store.getSnapshot().summary).not.toBe(previousSummary);
    expect(store.getSnapshot().summary?.config).toEqual(nextConfig);
    expect(previousSummary?.config.contextTokenBudget).toBe(400);
  });

  it("records error messages and falls back cleanly for non-Error rejections and sync throws", async () => {
    const { http, get } = makeMockHttp();
    get
      .mockRejectedValueOnce(new Error("Network down"))
      .mockRejectedValueOnce("unexpected string")
      .mockImplementationOnce(() => {
        throw new Error("Sync boom");
      });

    const store = createBriefingsSummaryStore(() => http);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Network down" });
    expect(store.shouldFetch(http)).toBe(false);

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Failed to load Briefings summary" });

    await store.refresh();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: "Sync boom" });
  });

  it("invalidates both resolving and rejecting in-flight fetches on reset without clobbering subsequent refreshes", async () => {
    const first = deferred<BriefingsSummaryResponse>();
    const second = deferred<BriefingsSummaryResponse>();
    const third = deferred<BriefingsSummaryResponse>();
    const { http, get } = makeMockHttp();
    get.mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise).mockReturnValueOnce(third.promise);

    const store = createBriefingsSummaryStore(() => http);

    const p1 = store.refresh();
    store.reset();
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });

    const p2 = store.refresh();
    first.resolve(makeSummary({ upcomingMeetingsCount: 111 }));
    await p1;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    store.reset();
    const p3 = store.refresh();
    second.reject(new Error("stale failure"));
    await p2;
    expect(store.getSnapshot()).toEqual({ summary: null, loading: true, error: null });

    const freshSummary = makeSummary({ upcomingMeetingsCount: 7 });
    third.resolve(freshSummary);
    await p3;
    expect(store.getSnapshot()).toEqual({ summary: freshSummary, loading: false, error: null });
  });
});

describe("createBriefingsExtension kernel integration", () => {
  it("registers slots, forwards lifecycle hooks, refreshes on briefings events, ignores other plugins, resets on server_change/sign_out, and cleans up on unregister", async () => {
    const summary1 = makeSummary({ upcomingMeetingsCount: 2 });
    const summary2 = makeSummary({ upcomingMeetingsCount: 5 });
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary1).mockResolvedValueOnce(summary2);

    const events: string[] = [];
    const store = createBriefingsSummaryStore();
    const slotComponent = { name: "BriefingsSidebar" };

    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, http);

    const plugin = createBriefingsExtension({
      manifest: {
        uiSlots: [{ slot: "sidebar_section", slotId: "briefings-sidebar", title: "Briefings", priority: 35 }],
      },
      store,
      slots: [
        {
          slotId: "briefings-sidebar",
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
    expect(resolvedSlots[0]?.declaration.slotId).toBe("briefings-sidebar");
    expect(await resolvedSlots[0]?.loader()).toEqual({ default: slotComponent });

    await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    await kernel.dispatchLifecycle({ type: "foreground" });
    expect(events).toEqual(["boot", "foreground"]);

    expect(kernel.emitEvent({ pluginId: "health", topic: "health_synced" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(0);

    expect(kernel.emitEvent({ pluginId: BRIEFINGS_PLUGIN_ID, topic: "briefings_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(1);
    expect(store.getSnapshot().summary).toEqual(summary1);

    await kernel.dispatchLifecycle({ type: "server_change", previousServerId: "srv-1", serverId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[2]).toBe("server_change:cleared");

    expect(kernel.emitEvent({ pluginId: BRIEFINGS_PLUGIN_ID, topic: "briefings_updated" })).toBe(1);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
    expect(store.getSnapshot().summary).toEqual(summary2);

    await kernel.dispatchLifecycle({ type: "sign_out", previousServerId: "srv-2" });
    expect(store.getSnapshot()).toEqual({ summary: null, loading: false, error: null });
    expect(events[3]).toBe("sign_out:cleared");

    expect(kernel.unregisterPlugin(BRIEFINGS_PLUGIN_ID)).toBe(true);
    expect(kernel.resolveSlots("sidebar_section")).toHaveLength(0);
    expect(kernel.emitEvent({ pluginId: BRIEFINGS_PLUGIN_ID, topic: "briefings_updated" })).toBe(0);
    await flushMicrotasks();
    expect(get).toHaveBeenCalledTimes(2);
  });

  it("uses a custom getHttp adapter when provided instead of HOST_HTTP_TOKEN", async () => {
    const defaultHttp = makeMockHttp();
    const customHttp = makeMockHttp();
    const summary = makeSummary();
    customHttp.get.mockResolvedValueOnce(summary);

    const store = createBriefingsSummaryStore();
    const kernel = createClientKernel({ platform: "desktop" });
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp.http);
    kernel.registerPlugin(
      createBriefingsExtension({
        store,
        getHttp: () => customHttp.http,
      }),
    );

    expect(kernel.emitEvent({ pluginId: BRIEFINGS_PLUGIN_ID, topic: "briefings_updated" })).toBe(1);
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
    const digest: BriefingsDigestResponse = {
      generatedAt: 1234,
      includeInContext: false,
      kind: "morning_brief",
      markdown: "# Morning Brief",
      persisted: true,
      runId: "run-1",
      title: "Morning Brief",
    };
    expectValidRoundTrip(buildBriefingsSettingsView({ summary: null, loading: false, error: null }));
    expectValidRoundTrip(buildBriefingsSettingsView({ summary: null, loading: true, error: null }));
    expectValidRoundTrip(buildBriefingsSettingsView({ summary: null, loading: false, error: "Request failed" }));

    const noNightly = makeSummary({ config: { ...makeSummary().config, lastNightlyRunDay: null }, contextFramesServed: 1 });
    expectValidRoundTrip(buildBriefingsSettingsView({ summary: noNightly, loading: false, error: null }));

    const withDigest = expectValidRoundTrip(
      buildBriefingsSettingsView({ summary: makeSummary(), loading: false, error: null, generatingDigest: true, digestPreview: digest }),
    );
    expect(withDigest.id).toBe("briefings.settings");
    expect(withDigest.nodes.some((n) => n.kind === "section" && n.id === "briefings-digest-preview")).toBe(true);
  });

  it("builds valid JSON-serializable sidebar views across loading, error, empty, and active prep states", () => {
    expectValidRoundTrip(buildBriefingsSidebarView({ summary: null, loading: true, error: null }));
    expectValidRoundTrip(buildBriefingsSidebarView({ summary: null, loading: false, error: "Unavailable" }));

    const empty = makeSummary({ activePreps: [], activePrepsCount: 0 });
    const emptyDoc = expectValidRoundTrip(buildBriefingsSidebarView({ summary: empty, loading: false, error: null }));
    const emptySection = emptyDoc.nodes[0];
    expect(emptySection?.kind === "section" && emptySection.defaultExpanded).toBe(false);

    const activeDoc = expectValidRoundTrip(buildBriefingsSidebarView({ summary: makeSummary(), loading: false, error: null }));
    const activeSection = activeDoc.nodes[0];
    expect(activeSection?.kind === "section" && activeSection.badge).toBe("1");
    expect(activeSection?.kind === "section" && activeSection.children[0]?.kind === "list_row").toBe(true);
  });

  it("memoizes getDocument(), notifies subscribers, captures digest previews, and routes prep actions", async () => {
    const summary = makeSummary();
    const digest: BriefingsDigestResponse = {
      generatedAt: 1234,
      includeInContext: false,
      kind: "morning_brief",
      markdown: "# Digest",
      persisted: true,
      runId: "run-9",
      title: "Morning Brief",
    };
    const { http, get } = makeMockHttp();
    get.mockResolvedValueOnce(summary);

    const store = createBriefingsSummaryStore(() => http);
    const onRefresh = vi.fn<() => Promise<void>>(() => Promise.resolve());
    const onUpdateConfig = vi.fn((patch: BriefingsConfigUpdateRequest): BriefingsConfigView => {
      const base = store.getSnapshot().summary?.config ?? summary.config;
      return {
        contextTokenBudget: patch.contextTokenBudget ?? base.contextTokenBudget,
        meetingPrepEnabled: patch.meetingPrepEnabled ?? base.meetingPrepEnabled,
        nightlyReviewEnabled: patch.nightlyReviewEnabled ?? base.nightlyReviewEnabled,
        reportDigestEnabled: patch.reportDigestEnabled ?? base.reportDigestEnabled,
        lastNightlyRunDay: base.lastNightlyRunDay,
      };
    });
    const onGenerateDigest = vi.fn(() => Promise.resolve(digest));
    const onOpenSettings = vi.fn();
    const onOpenPrep = vi.fn();

    const provider = createBriefingsDeclarativeViewProvider({
      store,
      onRefresh,
      onUpdateConfig,
      onGenerateDigest,
      onOpenSettings,
      onOpenPrep,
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

    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.openSettings });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.toggleMeetingPrep, value: false });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.toggleNightlyReview });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.toggleReportDigest, value: false });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.generateDigest });
    await provider.onAction?.({ actionId: "open_prep:prep-1" });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.openPrep, value: "prep-1" });
    await provider.onAction?.({ actionId: "open_prep:missing" });
    await provider.onAction?.({ actionId: "unknown_action" });

    expect(onRefresh).toHaveBeenCalledTimes(1);
    expect(onOpenSettings).toHaveBeenCalledTimes(2);
    expect(onOpenPrep).toHaveBeenCalledTimes(2);
    expect(onOpenPrep).toHaveBeenCalledWith(summary.activePreps[0]);
    expect(onGenerateDigest).toHaveBeenCalledTimes(1);
    expect(onUpdateConfig).toHaveBeenNthCalledWith(1, { meetingPrepEnabled: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(2, { nightlyReviewEnabled: false });
    expect(onUpdateConfig).toHaveBeenNthCalledWith(3, { reportDigestEnabled: false });
    expect(provider.getDocument().nodes.some((n) => n.kind === "section" && n.id === "briefings-digest-preview")).toBe(true);
    expectValidRoundTrip(provider.getDocument());

    const beforeUnsubCount = listener.mock.calls.length;
    unsub();
    store.reset();
    expect(listener).toHaveBeenCalledTimes(beforeUnsubCount);

    const sidebarProvider = createBriefingsDeclarativeViewProvider({ store, surface: "sidebar", onOpenSettings });
    expect(sidebarProvider.getDocument().id).toBe("briefings.sidebar");
    expectValidRoundTrip(sidebarProvider.getDocument());
  });

  it("falls back to getHttp client for refresh, config toggle, and digest generation", async () => {
    const summary = makeSummary();
    const updatedConfig: BriefingsConfigView = { ...summary.config, reportDigestEnabled: false };
    const digest: BriefingsDigestResponse = {
      generatedAt: 5000,
      includeInContext: false,
      kind: "morning_brief",
      markdown: "# Fresh Digest",
      persisted: true,
      runId: "run-2",
      title: "Morning Brief",
    };
    const { http, get, post } = makeMockHttp();
    get.mockResolvedValueOnce(summary).mockResolvedValueOnce(summary);
    post.mockResolvedValueOnce(updatedConfig).mockResolvedValueOnce(digest);

    const store = createBriefingsSummaryStore();
    const provider = createBriefingsDeclarativeViewProvider({ store, getHttp: () => http });

    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.refresh });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.toggleReportDigest, value: false });
    await provider.onAction?.({ actionId: BRIEFINGS_VIEW_ACTIONS.generateDigest });

    expect(post).toHaveBeenNthCalledWith(1, "/api/plugins/briefings/config", { reportDigestEnabled: false });
    expect(post).toHaveBeenNthCalledWith(2, "/api/plugins/briefings/digests", { kind: "morning_brief", persist: true });
    expect(provider.getDocument().nodes.some((n) => n.kind === "section" && n.id === "briefings-digest-preview")).toBe(true);
  });
});
