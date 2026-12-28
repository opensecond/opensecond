import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { ApiError, type OpenSecondApiClient } from "@/api/client.ts";
import type { MemorySummaryResponse, PerceiveSummaryResponse, PluginDescriptor, WakeSummaryResponse } from "@/api/types.ts";
import { ThemeProvider, ToastProvider } from "@/design-system/index.ts";
import { SettingsAboutYouPane } from "@/features/settings/SettingsPrivacyUpdatesShortcutsPanes.tsx";
import { PluginSlot } from "@/plugins/PluginSlot.tsx";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { resetMemorySummaryCache } from "@/plugins/memory/memorySummaryCache.ts";
import { resetPerceiveSummaryCache } from "@/plugins/perceive/PerceiveSettingsPanel.tsx";
import { clearPluginSlotRegistry } from "@/plugins/registry.ts";
import WakeSettingsPanel from "@/plugins/wake/WakeSettingsPanel.tsx";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";

beforeEach(() => {
  clearPluginSlotRegistry();
  resetMemorySummaryCache();
  resetPerceiveSummaryCache();
  resetDesktopKernelForTests();
});

afterEach(() => {
  cleanup();
  clearPluginSlotRegistry();
  resetMemorySummaryCache();
  resetPerceiveSummaryCache();
  resetDesktopKernelForTests();
});

function wrap(ui: React.ReactNode, store: ReturnType<typeof createWorkspaceStore>) {
  return render(
    <ThemeProvider>
      <ToastProvider>
        <WorkspaceStoreProvider value={store}>{ui}</WorkspaceStoreProvider>
      </ToastProvider>
    </ThemeProvider>,
  );
}

const MEMORY_PLUGIN: PluginDescriptor = {
  id: "memory",
  name: "Memory & Retrieval",
  version: "0.1.0",
  description: "Memory",
  enabled: true,
  defaultEnabled: true,
  capabilities: ["read_memory"],
  hooks: ["before_turn_context"],
  migrations: [],
  uiSlots: [
    { slot: "settings.panel", slotId: "memory-settings", title: "Memory", priority: 70 },
    { slot: "sidebar.section", slotId: "memory-sidebar", title: "Memory Cues", priority: 55 },
  ],
  routePrefix: "/api/plugins/memory",
  settingsSchema: null,
  health: { status: "healthy", message: "ok", consecutiveFailures: 0, totalFailures: 0 },
};

const PERCEIVE_PLUGIN: PluginDescriptor = {
  ...MEMORY_PLUGIN,
  id: "perceive",
  name: "Perceive",
  uiSlots: [{ slot: "settings.panel", slotId: "perceive-settings", title: "Perceive", priority: 55 }],
  routePrefix: "/api/plugins/perceive",
};

const MEMORY_SUMMARY: MemorySummaryResponse = {
  pluginId: "memory",
  config: {
    turnContextEnabled: true,
    afterTurnLearningEnabled: true,
    signalObservationEnabled: true,
    autoMatchFacts: true,
    autoMatchEpisodes: true,
    contextTokenBudget: 640,
  },
  facts: { total: 4, confirmed: 3, pending: 0, pinned: 0, hidden: 0, sensitive: 0, tombstones: 0, superseded: 1 },
  learning: { lessons: 1, activeTrials: 0, recentCorrections: 0, untriagedCandidates: 0 },
  recall: { indexedDocs: 12, embeddedDocs: 12, hasEmbedder: true, embedModel: "embed-v1" },
  profile: { day: "2026-12-20", estimatedTokens: 40, eligibleFacts: 3, markdown: "OK" },
  cuesCount: 2,
  observationsCount: 0,
  contextFramesServed: 2,
  turnsObserved: 1,
  taskEventsObserved: 0,
  signalEventsObserved: 0,
  searchesObserved: 0,
  episodesPushed: 0,
  cognition: {
    activeClaims: 3,
    supersededClaims: 1,
    heldClaims: 0,
    contestedClaims: 2,
    openConflicts: 1,
    lowTrustFacts: 0,
    groundingReceipts: 4,
    revisionReceipts: 2,
    rejectedByEntrenchment: 1,
  },
  mnemonic: {
    concepts: 2,
    links: 1,
    retentionItems: 1,
    dueItems: 1,
    belowThresholdItems: 1,
    reviewsRecorded: 3,
    hasPrerequisiteCycle: false,
  },
  activeCues: [
    {
      cueId: "cue-s1",
      title: "Personal cue",
      content: "keep calm",
      spaceId: 1,
      priority: 80,
      includeInContext: true,
      source: "manual",
      createdAt: 1,
      updatedAt: 1,
    },
    {
      cueId: "cue-s2",
      title: "Other space cue",
      content: "hidden",
      spaceId: 2,
      priority: 70,
      includeInContext: true,
      source: "manual",
      createdAt: 1,
      updatedAt: 1,
    },
  ],
  recentObservations: [],
};

const PERCEIVE_SUMMARY: PerceiveSummaryResponse = {
  pluginId: "perceive",
  config: {
    backend: "local_llama_cpp",
    injectTurnContext: true,
    observeTurns: true,
    modelId: "perceive-1.7b",
    modelVersion: "v2",
    inferenceTimeoutMs: 2500,
    maxContextTokens: 240,
  },
  backend: { kind: "local_llama_cpp", label: "Local llama-server", configured: true, reachable: true, detail: "ok" },
  calibration: {
    loaded: true,
    source: "calibration.json",
    tauLow: 0.35,
    tauHigh: 0.88,
    targetRiskAlpha: 0.05,
    calibrationN: 512,
    plattSlope: 4.1,
    plattIntercept: -1.2,
    plattL2Reg: 0.01,
    minMutationMargin: 0.2,
    confidenceFeature: "decision_composite",
    onlineUpdates: 2,
  },
  artifact: {
    weightsBundled: false,
    recommendedModelId: "perceive-1.7b",
    recommendedModelVersion: "v2",
    recommendedQuantizations: ["Q4_K_M"],
    verified: true,
    manifestLoaded: true,
    manifestVersion: "v2",
  },
  grounding: { active: true, consumers: ["memory"], packetsEmitted: 10, packetsDelivered: 10 },
  telemetry: {
    totalDecisions: 5,
    acceptedLocal: 4,
    escalated: 1,
    abstained: 0,
    mutatedClaims: 2,
    quarantinedClaims: 0,
    saturationWarnings: 0,
    backendFailures: 0,
    feedbackUpdates: 2,
  },
  storedDecisionsCount: 5,
};

const WAKE_SUMMARY: WakeSummaryResponse = {
  config: {
    mode: "active",
    baseCost: 1.5,
    quietHoursPenalty: 4.0,
    askEnabled: true,
    askEffort: 1,
    actGain: 5,
    wrongActCost: 2,
    missCost: 4,
    askMinStakes: 1,
    actThreshold: 0.85,
    askThreshold: 0.11,
    forgetting: true,
    forgettingHalfLifeSecs: 604800,
    cusumThreshold: 4.5,
    alwaysWakeKinds: ["direct_message"],
    digestAfterSecs: 3600,
    minFitSamples: 20,
  },
  days: 7,
  receipts: 25,
  score: {
    joined: 25,
    replied: 12,
    worked: 2,
    wouldWake: 10,
    wouldAsk: 3,
    wouldDefer: 7,
    wouldDrop: 5,
    appliedAsk: 3,
    askReplied: 2,
    askNoReply: 1,
    trueWakes: 9,
    wastedWakes: 1,
    missed: 2,
    saved: 13,
    precision: 0.9,
    recall: 0.82,
  },
  sources: [],
};

describe("Wave 3 Memory Cognition, ConceptGraph, FSRS-5, Perceive & Wake UI", () => {
  it("filters sidebar cues by active Space and shows conflict/FSRS-5 due badges", async () => {
    const mockClient = { getMemorySummary: vi.fn().mockResolvedValue(MEMORY_SUMMARY) } as unknown as OpenSecondApiClient;
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      activeSpaceId: 1,
      plugins: [MEMORY_PLUGIN],
      pluginsLoaded: true,
      getClient: () => mockClient,
    });
    wrap(<PluginSlot slot="sidebar.section" />, store);
    await screen.findByTestId("memory-sidebar-cue-cue-s1");
    expect(screen.queryByTestId("memory-sidebar-cue-cue-s2")).not.toBeInTheDocument();
    expect(screen.getByTestId("memory-sidebar-cognition-alerts")).toHaveTextContent("1 open conflict");
    expect(screen.getByTestId("memory-sidebar-cognition-alerts")).toHaveTextContent("1 due · 1 fading");
  });

  it("wires Grounding/Revisions conflict resolution, ConceptGraph link upsert, and FSRS-5 retention review", async () => {
    const resolveMemoryConflict = vi.fn().mockResolvedValue({ receiptId: "rev-2" });
    const upsertMemoryGraphLink = vi.fn().mockResolvedValue({});
    const reviewMemoryRetention = vi.fn().mockResolvedValue({
      reviewId: "r-1",
      outcome: "good",
      rating: "Good",
      elapsedDays: 2,
      retrievabilityBefore: 0.65,
      nextIntervalDays: 12.4,
      reviewedAt: 100,
      item: {
        itemId: "fact:prefs/editor",
        scopeId: "space:1",
        shared: false,
        title: "Editor preference",
        health: "solid",
        retrievability: 0.99,
        priorityFloor: 0.7,
        belowThreshold: false,
        reviewCount: 4,
        lapses: 0,
        ignoreCount: 0,
        manualBoostCount: 0,
        overdueDays: 0,
      },
    });
    const mockClient = {
      getMemorySummary: vi.fn().mockResolvedValue(MEMORY_SUMMARY),
      updateMemoryConfig: vi.fn().mockResolvedValue(MEMORY_SUMMARY.config),
      getMemoryGrounding: vi.fn().mockResolvedValue({
        total: 1,
        receipts: [
          {
            receiptId: "g-1",
            factId: "prefs/editor",
            claimId: "c-1",
            entityId: "ent-1",
            slotKey: "space:1/owner/editor",
            speaker: "owner",
            sourceRef: "msg:42",
            authority: "owner",
            polarity: "assert",
            groundingStatus: "grounded",
            confidence: 0.96,
            value: "Neovim",
            at: 1,
          },
        ],
      }),
      getMemoryRevisions: vi.fn().mockResolvedValue({
        total: 1,
        receipts: [
          {
            receiptId: "rev-1",
            factId: "prefs/editor",
            claimId: "c-2",
            slotKey: "space:1/owner/editor",
            outcome: "superseded",
            authority: "owner",
            speaker: "owner",
            sourceRef: "msg:43",
            supersededBy: "prefs/editor-v2",
            supersededIds: [],
            reason: "Newer owner statement",
            at: 2,
          },
        ],
        openConflicts: [
          {
            conflictId: "cf-1",
            slotKey: "space:1/owner/theme",
            openedAt: 1,
            contenders: [{ claimId: "cl-a", value: "dark", authority: "reported", confidence: 0.6, sources: ["msg:50"] }],
          },
        ],
      }),
      resolveMemoryConflict,
      getMemoryGraph: vi.fn().mockResolvedValue({
        hasPrerequisiteCycle: false,
        nodes: [
          {
            conceptId: "systems/raft",
            scopeId: "space:1",
            spaceId: 1,
            shared: false,
            title: "Raft",
            intuition: "Replicated log",
            topics: ["distributed"],
            retrievability: 0.9,
            health: "solid",
            belowThreshold: false,
            prerequisitesReady: true,
            unreadyPrerequisites: [],
            updatedAt: 1,
          },
        ],
        links: [],
      }),
      upsertMemoryGraphLink,
      getMemoryRetention: vi.fn().mockResolvedValue({
        total: 1,
        belowThresholdCount: 1,
        dueCount: 1,
        items: [
          {
            itemId: "fact:prefs/editor",
            scopeId: "space:1",
            shared: false,
            title: "Editor preference",
            health: "due",
            retrievability: 0.62,
            priorityFloor: 0.7,
            belowThreshold: true,
            reviewCount: 3,
            lapses: 0,
            ignoreCount: 0,
            manualBoostCount: 0,
            overdueDays: 1.2,
          },
        ],
      }),
      reviewMemoryRetention,
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", plugins: [MEMORY_PLUGIN], pluginsLoaded: true, getClient: () => mockClient });

    wrap(<PluginSlot slot="settings.panel" />, store);
    await screen.findByTestId("memory-settings-panel");

    fireEvent.click(within(screen.getByTestId("memory-cognition-tabs")).getByRole("radio", { name: "Grounding & Revisions" }));
    await waitFor(() => expect(screen.getByTestId("memory-grounding-list")).toHaveTextContent("msg:42"));
    expect(screen.getByTestId("memory-revisions-list")).toHaveTextContent("superseded by prefs/editor-v2");
    fireEvent.click(screen.getByTestId("resolve-conflict-cf-1-cl-a"));
    await waitFor(() => expect(resolveMemoryConflict).toHaveBeenCalledWith({ conflictId: "cf-1", winningClaimId: "cl-a" }));

    fireEvent.click(within(screen.getByTestId("memory-cognition-tabs")).getByRole("radio", { name: "Concept Graph" }));
    expect(await screen.findByTestId("memory-graph-node-systems/raft")).toBeInTheDocument();
    const form = screen.getByTestId("memory-graph-link-form");
    fireEvent.change(within(form).getByPlaceholderText("e.g. systems/raft"), { target: { value: "systems/raft" } });
    fireEvent.change(within(form).getByPlaceholderText("e.g. systems/quorums"), { target: { value: "systems/quorums" } });
    fireEvent.click(within(form).getByRole("button", { name: "Add link" }));
    await waitFor(() =>
      expect(upsertMemoryGraphLink).toHaveBeenCalledWith(
        expect.objectContaining({ fromConceptId: "systems/raft", toConceptId: "systems/quorums", kind: "requires" }),
      ),
    );

    fireEvent.click(within(screen.getByTestId("memory-cognition-tabs")).getByRole("radio", { name: "FSRS-5 Retention" }));
    const item = await screen.findByTestId("memory-retention-item-fact:prefs/editor");
    expect(item).toHaveTextContent("Below floor");
    fireEvent.click(within(item).getByRole("button", { name: "Good" }));
    await waitFor(() => expect(reviewMemoryRetention).toHaveBeenCalledWith("fact:prefs/editor", { outcome: "good" }));
    expect(await within(item).findByText(/Next 12\.4d/)).toBeInTheDocument();
  });

  it("renders Perceive chat grounding status, backend probe, and calibration reload errors cleanly", async () => {
    const mockClient = {
      getPerceivePluginSummary: vi.fn().mockResolvedValue(PERCEIVE_SUMMARY),
      updatePerceivePluginConfig: vi.fn().mockResolvedValue(PERCEIVE_SUMMARY.config),
      probePerceivePlugin: vi.fn().mockResolvedValue({
        backend: { ...PERCEIVE_SUMMARY.backend, latencyMs: 12.4 },
        calibrationLoaded: true,
        artifactVerified: true,
        groundingActive: true,
        checkedAt: 1,
      }),
      reloadPerceiveCalibration: vi.fn().mockRejectedValue(new Error("SHA-256 mismatch")),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", plugins: [PERCEIVE_PLUGIN], pluginsLoaded: true, getClient: () => mockClient });
    wrap(<PluginSlot slot="settings.panel" />, store);

    expect(await screen.findByTestId("perceive-grounding-status")).toHaveTextContent("Chat grounding: Active");
    fireEvent.click(screen.getByTestId("perceive-probe-btn"));
    expect(await screen.findByTestId("perceive-probe-result")).toHaveTextContent("12.4 ms");

    fireEvent.click(screen.getByTestId("perceive-reload-calibration-btn"));
    fireEvent.click(screen.getByRole("button", { name: "Verify & reload" }));
    expect(await screen.findByTestId("perceive-action-error")).toHaveTextContent("SHA-256 mismatch");
  });

  it("renders Wake Active controls, switches mode, and handles fit/apply 422 cleanly", async () => {
    const updateWakeConfig = vi.fn().mockResolvedValue({ ...WAKE_SUMMARY.config, mode: "shadow" });
    const applyWakeFit = vi
      .fn()
      .mockRejectedValueOnce(new ApiError(422, "Need at least 20 labelled samples"))
      .mockResolvedValueOnce({
        applied: true,
        days: 7,
        samples: 25,
        minSamples: 20,
        previousBaseCost: 1.5,
        previousQuietHoursPenalty: 4.0,
        currentLoss: 10,
        fittedLoss: 8,
        config: { ...WAKE_SUMMARY.config, baseCost: 2.2 },
      });
    const mockClient = {
      getWakeSummary: vi.fn().mockResolvedValue(WAKE_SUMMARY),
      updateWakeConfig,
      getWakeFit: vi.fn().mockResolvedValue({
        days: 7,
        samples: 25,
        minSamples: 20,
        daytimeSamples: 20,
        quietSamples: 5,
        canApply: true,
        currentBaseCost: 1.5,
        currentQuietHoursPenalty: 4.0,
        baseCost: 2.2,
        current: { trueWakes: 9, wastedWakes: 1, missed: 2, saved: 13 },
        fitted: { trueWakes: 9, wastedWakes: 0, missed: 2, saved: 14 },
        wakeAll: { trueWakes: 11, wastedWakes: 14, missed: 0, saved: 0 },
        random: { precision: 0.4, recall: 0.4, expectedLoss: 12 },
        currentLoss: 10,
        fittedLoss: 8,
      }),
      applyWakeFit,
      getWakeReceipts: vi.fn().mockResolvedValue({ receipts: [] }),
    } as unknown as OpenSecondApiClient;

    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ connectionMode: "live", getClient: () => mockClient });
    wrap(<WakeSettingsPanel />, store);

    await screen.findByTestId("wake-settings-panel");
    fireEvent.click(within(screen.getByTestId("wake-mode-control")).getByRole("radio", { name: "Shadow" }));
    await waitFor(() => expect(updateWakeConfig).toHaveBeenCalledWith({ mode: "shadow" }));

    fireEvent.click(screen.getByRole("button", { name: "Check fit" }));
    fireEvent.click(await screen.findByTestId("wake-fit-apply-btn"));
    expect(await screen.findByTestId("wake-fit-error")).toHaveTextContent("Need at least 20 labelled samples");
    fireEvent.click(screen.getByTestId("wake-fit-apply-btn"));
    await waitFor(() => expect(applyWakeFit).toHaveBeenCalledTimes(2));
  });

  it("filters facts by Space and renders grounding, superseded, and FSRS-5 badges in SettingsAboutYouPane", async () => {
    const getFacts = vi.fn().mockResolvedValue({
      facts: [
        {
          id: "prefs/old",
          category: "preferences",
          title: "Old editor",
          text: "Vim",
          source: "chat",
          updated: "2026-12-20T00:00:00Z",
          authority: "owner",
          groundingStatus: "grounded",
          supersededBy: "prefs/new",
          retentionHealth: "due",
          belowThreshold: true,
        },
      ],
      lessons: [],
      trials: [],
    });
    const mockClient = { getFacts } as unknown as OpenSecondApiClient;
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({
      connectionMode: "live",
      spaces: [
        { id: 1, name: "Personal", slug: "personal", kind: "personal", personal: true, createdAt: "2026-12-18T00:00:00Z" },
        { id: 2, name: "Eng", slug: "eng", kind: "shared", personal: false, createdAt: "2026-12-18T00:00:00Z" },
      ],
      getClient: () => mockClient,
    });
    wrap(<SettingsAboutYouPane />, store);

    expect(await screen.findByText("Superseded by prefs/new")).toBeInTheDocument();
    expect(screen.getByText("grounded")).toBeInTheDocument();
    expect(screen.getByText("Below floor")).toBeInTheDocument();

    fireEvent.click(within(screen.getByTestId("about-you-space-filter")).getByRole("combobox"));
    fireEvent.click(await screen.findByRole("option", { name: "Eng" }));
    await waitFor(() => expect(getFacts).toHaveBeenCalledWith({ spaceId: 2 }));
  });
});
