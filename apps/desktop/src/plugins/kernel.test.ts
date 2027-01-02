import { createElement } from "react";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import {
  HOST_HTTP_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  createNoopHostUi,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientSlotKind,
} from "@opensecond/client-kernel";
import { createClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { OpenSecondApiClient } from "@/api/client.ts";
import type { ApiTransport } from "@/api/client/transport.ts";
import type { PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { ToastProvider } from "@/design-system/primitives/Toast.tsx";
import { useKernelRoomFocusState } from "@/features/chat/focusRailStore.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { desktopPerf } from "@/state/clientPerf.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import { createDesktopHostUi, registerDesktopToastSink, type DesktopToastInput } from "./hostUi.ts";
import { AGENTS_PLUGIN_ID, TEAMMATES_PAGE_ROUTE_ID } from "./agents/agentsRouteIds.ts";
import { BROWSER_PAGE_ROUTE_ID, BROWSER_PLUGIN_ID } from "./browser/index.ts";
import { CALENDAR_PAGE_ROUTE_ID } from "./calendar/index.ts";
import { CLOUD_VM_PLUGIN_ID } from "./cloudVm/index.ts";
import { DIARY_PAGE_ROUTE_ID, DIARY_QUICK_NOTE_ROUTE_ID } from "./diary/index.ts";
import { JOBQ_BOARD_ROUTE_ID } from "./jobq/index.ts";
import { LAB_PAGE_ROUTE_ID } from "./lab/index.ts";
import { MEMORY_PAGE_ROUTE_ID } from "./memory/index.ts";
import { ONBOARDING_PAGE_ROUTE_ID } from "./onboarding/index.ts";
import {
  DESKTOP_PERF_TOKEN,
  DESKTOP_STORE_TOKEN,
  PluginSlot,
  bindDesktopKernelLifecycle,
  clearPluginSlotRegistry,
  createDesktopHostHttp,
  createDesktopKernel,
  getPluginSlotComponent,
  hasPluginSlotComponent,
  registerBuiltInPluginSlots,
  registerPluginSlotComponent,
  resetDesktopKernelForTests,
  setDesktopKernel,
  toDesktopNetworkLink,
} from "./index.ts";

function makeFakeWindow() {
  const listeners = new Map<string, Set<EventListenerOrEventListenerObject>>();
  return {
    addEventListener(type: string, listener: EventListenerOrEventListenerObject): void {
      const set = listeners.get(type) ?? new Set();
      set.add(listener);
      listeners.set(type, set);
    },
    removeEventListener(type: string, listener: EventListenerOrEventListenerObject): void {
      listeners.get(type)?.delete(listener);
    },
    emit(type: string): void {
      for (const listener of listeners.get(type) ?? []) {
        if (typeof listener === "function") listener(new Event(type));
        else listener.handleEvent(new Event(type));
      }
    },
    listenerCount(type: string): number {
      return listeners.get(type)?.size ?? 0;
    },
  };
}

function makeFakeDocument(initialHidden = false, initialFocused = true) {
  const target = makeFakeWindow();
  return {
    hidden: initialHidden,
    focused: initialFocused,
    hasFocus() {
      return this.focused;
    },
    addEventListener: target.addEventListener.bind(target),
    removeEventListener: target.removeEventListener.bind(target),
    emit: target.emit.bind(target),
    listenerCount: target.listenerCount.bind(target),
  };
}

afterEach(() => {
  cleanup();
  clearPluginSlotRegistry();
  desktopPerf.clear();
  resetDesktopKernelForTests();
});

describe("desktop client kernel lifecycle", () => {
  it("registers typed store and perf service tokens and preserves slot registry exports", () => {
    const perf = createClientPerfBuffer({ capacity: 16 });
    const store = createWorkspaceStore({ demoMode: null });
    const kernel = createDesktopKernel({ services: { perf, store } });

    expect(kernel.platform).toBe("desktop");
    expect(kernel.getService(DESKTOP_PERF_TOKEN)).toBe(perf);
    expect(kernel.getService(DESKTOP_STORE_TOKEN)).toBe(store);

    registerPluginSlotComponent("sample", "sample-rail", () => Promise.resolve({ default: () => null }));
    expect(getPluginSlotComponent("sample", "sample-rail")).toBeDefined();
    store.getState().dispose();
  });

  it("maps Desktop online flags and connection/link kinds via toDesktopNetworkLink", () => {
    expect(toDesktopNetworkLink(false, "wifi")).toBe("offline");
    expect(toDesktopNetworkLink(true, "no_internet")).toBe("offline");
    expect(toDesktopNetworkLink(true, "offline")).toBe("offline");
    expect(toDesktopNetworkLink(true, "none")).toBe("offline");
    expect(toDesktopNetworkLink(true, "wifi")).toBe("wifi");
    expect(toDesktopNetworkLink(true, "cellular")).toBe("cellular");
    expect(toDesktopNetworkLink(true, "ethernet")).toBe("ethernet");
    expect(toDesktopNetworkLink(true, "live")).toBe("unknown");
    expect(toDesktopNetworkLink(true, null)).toBe("unknown");
  });

  it("dispatches boot, server_change, sign_out, deduplicated network_change, and foreground/background events and cleans up", async () => {
    const store = createWorkspaceStore({ demoMode: null });
    const events: ClientLifecycleEvent[] = [];
    const win = makeFakeWindow();
    const doc = makeFakeDocument(false, true);
    let navOnline = true;

    const kernel = createDesktopKernel();
    const unbind = bindDesktopKernelLifecycle(store, {
      kernel,
      win,
      doc,
      getNavigatorOnline: () => navOnline,
      dispatch: (event) => {
        events.push(event);
        return Promise.resolve({ ok: [], failed: [] });
      },
    });

    expect(kernel.getService(DESKTOP_STORE_TOKEN)).toBe(store);
    expect(events).toEqual([{ type: "boot", serverId: null }]);

    // Connecting to a server emits server_change.
    store.setState({ connectionMode: "live", primaryUrl: "http://hut-a.local", activeUrl: "http://hut-a.local" });
    // Switching servers emits server_change with previousServerId.
    store.setState({ primaryUrl: "http://hut-b.local", activeUrl: "http://hut-b.local" });
    // Duplicate network state change is ignored.
    store.setState({ connectionMode: "no_internet" });
    store.setState({ connectionMode: "offline" });
    // Window offline event when already offline is deduplicated; online transitions back.
    win.emit("offline");
    navOnline = true;
    store.setState({ connectionMode: "live" });
    win.emit("online");
    // Sign-out emits sign_out with previousServerId.
    store.setState({ connectionMode: "signed_out" });

    // Visibility/focus changes are deduplicated.
    win.emit("blur");
    doc.hidden = true;
    doc.emit("visibilitychange");
    doc.hidden = false;
    doc.emit("visibilitychange");
    win.emit("focus");

    await Promise.resolve();
    expect(events).toEqual([
      { type: "boot", serverId: null },
      { type: "server_change", previousServerId: null, serverId: "http://hut-a.local" },
      { type: "server_change", previousServerId: "http://hut-a.local", serverId: "http://hut-b.local" },
      { type: "network_change", online: false, link: "offline" },
      { type: "network_change", online: true, link: "unknown" },
      { type: "sign_out", previousServerId: "http://hut-b.local" },
      { type: "background" },
      { type: "foreground" },
    ]);

    unbind();
    expect(win.listenerCount("online")).toBe(0);
    expect(win.listenerCount("offline")).toBe(0);
    expect(win.listenerCount("focus")).toBe(0);
    expect(win.listenerCount("blur")).toBe(0);
    expect(doc.listenerCount("visibilitychange")).toBe(0);

    // After unbind, further changes do not dispatch.
    const countAfterUnbind = events.length;
    store.setState({ connectionMode: "live", activeUrl: "http://hut-c.local" });
    win.emit("blur");
    expect(events.length).toBe(countAfterUnbind);
    store.getState().dispose();
  });

  it("isolates throwing plugin hooks so sibling plugins run in dependency order and errors increment plugin_error", async () => {
    const perf = createClientPerfBuffer({ capacity: 16 });
    const callOrder: string[] = [];
    const errors: string[] = [];

    const basePlugin: ClientPlugin = {
      manifest: {
        id: "alpha-base",
        name: "Alpha Base",
        version: "1.0.0",
        description: "Base lifecycle plugin",
        capabilities: ["lifecycle"],
      },
      hooks: {
        onBoot: () => {
          callOrder.push("alpha-base");
        },
      },
    };
    const throwingPlugin: ClientPlugin = {
      manifest: {
        id: "beta-faulty",
        name: "Beta Faulty",
        version: "1.0.0",
        description: "Throws during boot",
        capabilities: ["lifecycle"],
        dependsOn: ["alpha-base"],
      },
      hooks: {
        onBoot: () => {
          callOrder.push("beta-faulty");
          throw new Error("boom");
        },
      },
    };
    const siblingPlugin: ClientPlugin = {
      manifest: {
        id: "gamma-sibling",
        name: "Gamma Sibling",
        version: "1.0.0",
        description: "Continues after fault",
        capabilities: ["lifecycle"],
        dependsOn: ["alpha-base"],
      },
      hooks: {
        onBoot: () => {
          callOrder.push("gamma-sibling");
        },
      },
    };

    const kernelDefaultError = createDesktopKernel({ services: { perf }, plugins: [basePlugin, throwingPlugin, siblingPlugin] });
    const defaultResult = await kernelDefaultError.dispatchLifecycle({ type: "boot", serverId: "http://hut.local" });
    expect(callOrder).toEqual(["alpha-base", "beta-faulty", "gamma-sibling"]);
    expect(defaultResult.ok).toEqual(["alpha-base", "gamma-sibling"]);
    expect(defaultResult.failed).toHaveLength(1);
    expect(defaultResult.failed[0]?.pluginId).toBe("beta-faulty");
    expect(perf.getCounter("plugin_error")).toBe(1);

    const kernelCustomError = createDesktopKernel({
      services: { perf },
      plugins: [basePlugin, throwingPlugin, siblingPlugin],
      onPluginError: (pluginId, event) => {
        errors.push(`${pluginId}:${event.type}`);
      },
    });
    await kernelCustomError.dispatchLifecycle({ type: "boot", serverId: "http://hut.local" });
    expect(errors).toEqual(["beta-faulty:boot"]);
  });

  it("handles navigator offline events even when store mode stays live", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const events: ClientLifecycleEvent[] = [];
    const win = makeFakeWindow();
    const doc = makeFakeDocument(false, true);
    const onDispatchError = vi.fn();

    const unbind = bindDesktopKernelLifecycle(store, {
      win,
      doc,
      emitBoot: false,
      getNavigatorOnline: () => true,
      dispatch: (event) => {
        events.push(event);
        return Promise.resolve({ ok: [], failed: [] });
      },
      onDispatchError,
    });

    win.emit("offline");
    win.emit("online");
    unbind();

    expect(events).toEqual([
      { type: "network_change", online: false, link: "offline" },
      { type: "network_change", online: true, link: "unknown" },
    ]);
    expect(onDispatchError).not.toHaveBeenCalled();
    store.getState().dispose();
  });

  it("registers host SDK tokens, all 19 default built-in extensions, work_strip contribution, and event error accounting", async () => {
    const perf = createClientPerfBuffer({ capacity: 16 });
    const kernel = createDesktopKernel({ services: { perf } });

    expect(kernel.hasService(HOST_HTTP_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_STORAGE_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_NAVIGATION_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_UI_TOKEN)).toBe(true);

    expect(kernel.listPlugins().map((entry) => entry.manifest.id)).toEqual([
      "agents",
      "focus",
      "health",
      "briefings",
      "memory",
      "perceive",
      "wake",
      "jisr",
      "dark",
      "browser",
      "calendar",
      "cloud-vm",
      "diary",
      "jobq",
      "lab",
      "compact",
      "onboarding",
      "routines",
      "tasks",
      "theme",
    ]);
    // Minimal Core default: `agents` stays disabled until enabled by the server or user.
    expect(kernel.isPluginEnabled(AGENTS_PLUGIN_ID)).toBe(false);

    expect(kernel.resolveSlots("right_rail").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-stack-rail:80",
    ]);
    expect(kernel.resolveSlots("task_badge").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-task-badge:80",
    ]);
    expect(kernel.resolveSlots("command_palette").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-commands:80",
    ]);
    // Before lazy slot activation, only the eager focus extension exposes slots.
    expect(kernel.resolveSlots("settings_panel").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-settings:60",
    ]);
    expect(kernel.resolveSlots("sidebar_section").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual(
      [],
    );

    await kernel.activateForEvent("onSlot:settings_panel");

    expect(kernel.resolveSlots("settings_panel").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-settings:60",
      "memory:memory-settings:60",
      "health:health-settings:55",
      "briefings:briefings-settings:55",
      "tasks:tasks-settings:55",
      "perceive:perceive-settings:50",
      "wake:wake-settings:45",
      "jisr:jisr-settings:40",
    ]);
    expect(kernel.resolveSlots("sidebar_section").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "tasks:tasks-sidebar:65",
      "briefings:briefings-sidebar:50",
      "memory:memory-sidebar:45",
      "health:health-sidebar:40",
    ]);
    expect(kernel.resolveContributions("work_strip.room_focus")).toHaveLength(1);
    expect(kernel.resolveContributions("work_strip.room_focus")[0]?.pluginId).toBe("focus");

    clearPluginSlotRegistry();
    registerBuiltInPluginSlots();
    for (const [pluginId, slotId] of [
      ["briefings", "briefings-settings"],
      ["briefings", "briefings-sidebar"],
      ["memory", "memory-settings"],
      ["memory", "memory-sidebar"],
      ["perceive", "perceive-settings"],
      ["wake", "wake-settings"],
      ["jisr", "jisr-settings"],
      ["dark", "dark-settings"],
    ] as const) {
      expect(hasPluginSlotComponent(pluginId, slotId)).toBe(false);
    }

    const throwingEventPlugin: ClientPlugin = {
      manifest: {
        id: "faulty-events",
        name: "Faulty Events",
        version: "1.0.0",
        description: "Throws inside live event handler",
        capabilities: ["events"],
      },
      setup(ctx) {
        ctx.addDisposable(
          ctx.onEvent("boom", () => {
            throw new Error("event exploded");
          }),
        );
      },
    };
    const errKernel = createDesktopKernel({ services: { perf }, plugins: [throwingEventPlugin] });
    expect(errKernel.emitEvent({ topic: "boom" })).toBe(1);
    expect(perf.getCounter("plugin_error")).toBe(1);
  });

  it("normalizes /api paths and forwards query, signal, timeoutMs, and methods via createDesktopHostHttp", async () => {
    const controller = new AbortController();
    const get = vi.fn().mockResolvedValue({ ok: "get" });
    const post = vi.fn().mockResolvedValue({ ok: "post" });
    const put = vi.fn().mockResolvedValue({ ok: "put" });
    const patch = vi.fn().mockResolvedValue({ ok: "patch" });
    const del = vi.fn().mockResolvedValue({ ok: "delete" });
    const transport = { get, post, put, patch, del } as unknown as ApiTransport;

    const http = createDesktopHostHttp(() => transport);
    const opts = { query: { room: 7, active: true }, signal: controller.signal, timeoutMs: 3000 };

    await expect(http.get("/api/plugins/focus/state", opts)).resolves.toEqual({ ok: "get" });
    await expect(http.post("/api/plugins/focus/frames", { action: "pop" }, { timeoutMs: 1200 })).resolves.toEqual({ ok: "post" });
    await expect(http.put("/plugins/focus/config", { enabled: true })).resolves.toEqual({ ok: "put" });
    await expect(http.patch("plugins/external/demo", { enabled: false })).resolves.toEqual({ ok: "patch" });
    await expect(http.delete("/api/plugins/external/demo", { query: { force: 1 }, signal: controller.signal })).resolves.toEqual({
      ok: "delete",
    });

    expect(get).toHaveBeenCalledWith("plugins/focus/state", { room: 7, active: true }, opts);
    expect(post).toHaveBeenCalledWith("plugins/focus/frames", { action: "pop" }, { timeoutMs: 1200 });
    expect(put).toHaveBeenCalledWith("plugins/focus/config", { enabled: true }, undefined);
    expect(patch).toHaveBeenCalledWith("plugins/external/demo", { enabled: false }, undefined);
    expect(del).toHaveBeenCalledWith("plugins/external/demo", { force: 1 }, { query: { force: 1 }, signal: controller.signal });
  });

  it("supports partial mock OpenSecondApiClient fallback routes for all migrated extensions", async () => {
    const controller = new AbortController();
    const getBriefingsSummary = vi.fn().mockResolvedValue({ plugin: "briefings" });
    const updateBriefingsConfig = vi.fn().mockResolvedValue({ meetingPrepEnabled: false });
    const generateBriefingsDigest = vi.fn().mockResolvedValue({ kind: "morning_brief" });
    const getMemorySummary = vi.fn().mockResolvedValue({ plugin: "memory" });
    const getMemoryProfile = vi.fn().mockResolvedValue({ day: "2026-12-28" });
    const reviewMemoryRetention = vi.fn().mockResolvedValue({ rating: "Good" });
    const getPerceivePluginSummary = vi.fn().mockResolvedValue({ plugin: "perceive" });
    const reloadPerceiveCalibration = vi.fn().mockResolvedValue({ ok: true });
    const getWakeSummary = vi.fn().mockResolvedValue({ plugin: "wake" });
    const applyWakeFit = vi.fn().mockResolvedValue({ applied: true });
    const getJisrPluginStatus = vi.fn().mockResolvedValue({ plugin: "jisr" });
    const updateJisrPluginConfig = vi.fn().mockResolvedValue({ enabled: true });
    const getDarkPluginSummary = vi.fn().mockResolvedValue({ plugin: "dark" });
    const updateDarkPluginConfig = vi.fn().mockResolvedValue({ preferLocal: true });

    const mockClient: Partial<OpenSecondApiClient> = {
      getBriefingsSummary,
      updateBriefingsConfig,
      generateBriefingsDigest,
      getMemorySummary,
      getMemoryProfile,
      reviewMemoryRetention,
      getPerceivePluginSummary,
      reloadPerceiveCalibration,
      getWakeSummary,
      applyWakeFit,
      getJisrPluginStatus,
      updateJisrPluginConfig,
      getDarkPluginSummary,
      updateDarkPluginConfig,
    };

    const http = createDesktopHostHttp(() => mockClient as OpenSecondApiClient);

    await expect(http.get("/api/plugins/briefings/summary")).resolves.toEqual({ plugin: "briefings" });
    await expect(http.post("/api/plugins/briefings/config", { meetingPrepEnabled: false })).resolves.toEqual({
      meetingPrepEnabled: false,
    });
    await expect(http.post("/api/plugins/briefings/digests", { kind: "morning_brief", persist: true })).resolves.toEqual({
      kind: "morning_brief",
    });
    await expect(http.get("/api/plugins/memory/summary", { signal: controller.signal })).resolves.toEqual({ plugin: "memory" });
    await expect(http.get("/api/plugins/memory/profile", { query: { persistSnapshot: false } })).resolves.toEqual({
      day: "2026-12-28",
    });
    await expect(http.post("/api/plugins/memory/retention/fact%3Aprefs%2Feditor/review", { outcome: "good" })).resolves.toEqual({
      rating: "Good",
    });
    await expect(http.get("/api/plugins/perceive/summary")).resolves.toEqual({ plugin: "perceive" });
    await expect(http.post("/api/plugins/perceive/calibration/reload")).resolves.toEqual({ ok: true });
    await expect(http.get("/api/plugins/wake/summary", { query: { days: 7 } })).resolves.toEqual({ plugin: "wake" });
    await expect(http.post("/api/plugins/wake/fit/apply")).resolves.toEqual({ applied: true });
    await expect(http.get("/api/plugins/jisr/status")).resolves.toEqual({ plugin: "jisr" });
    await expect(http.post("/api/plugins/jisr/config", { enabled: true })).resolves.toEqual({ enabled: true });
    await expect(http.get("/api/plugins/dark/summary")).resolves.toEqual({ plugin: "dark" });
    await expect(http.post("/api/plugins/dark/config", { preferLocal: true })).resolves.toEqual({ preferLocal: true });

    expect(getBriefingsSummary).toHaveBeenCalledWith();
    expect(getMemorySummary).toHaveBeenCalledWith(controller.signal);
    expect(getMemoryProfile).toHaveBeenCalledWith({ persistSnapshot: false });
    expect(reviewMemoryRetention).toHaveBeenCalledWith("fact:prefs/editor", { outcome: "good" });
    expect(reloadPerceiveCalibration).toHaveBeenCalledWith({});
    expect(getWakeSummary).toHaveBeenCalledWith({ days: 7 });
    expect(applyWakeFit).toHaveBeenCalledWith({});

    await expect(http.get("/api/plugins/perceive/probe")).rejects.toThrow("Desktop host HTTP transport unavailable");
  });

  it("syncs server plugin enablement only once loaded and forwards live pluginEvents across ring-buffer slices", () => {
    const store = createWorkspaceStore({ demoMode: null });
    store.setState({ plugins: [], pluginsLoaded: false, pluginEvents: [] });

    const seen: string[] = [];
    const listenerPlugin: ClientPlugin = {
      manifest: {
        id: "focus",
        name: "Focus",
        version: "1.0.0",
        description: "Captures forwarded focus events",
        capabilities: ["events"],
        serverManaged: true,
        defaultEnabled: true,
      },
      setup(ctx) {
        ctx.addDisposable(
          ctx.onEvent({ pluginId: "focus" }, (evt) => {
            seen.push(`${evt.topic}:${evt.emittedAt ?? ""}`);
          }),
        );
      },
    };
    const kernel = createDesktopKernel({ plugins: [listenerPlugin] });
    const unbind = bindDesktopKernelLifecycle(store, { kernel, emitBoot: false });

    // Before pluginsLoaded / any descriptor arrives, serverManaged default remains unchanged.
    expect(kernel.isPluginEnabled("focus")).toBe(true);

    const focusDesc = (enabled: boolean): PluginDescriptor => ({
      id: "focus",
      name: "Focus",
      version: "1.0.0",
      description: "Focus plugin",
      enabled,
      defaultEnabled: true,
      capabilities: [],
      hooks: [],
      migrations: [],
      uiSlots: [],
      health: { status: enabled ? "healthy" : "disabled", consecutiveFailures: 0, totalFailures: 0 },
    });

    store.setState({ plugins: [focusDesc(false)], pluginsLoaded: true });
    expect(kernel.isPluginEnabled("focus")).toBe(false);

    store.setState({ plugins: [focusDesc(true)], pluginsLoaded: true });
    expect(kernel.isPluginEnabled("focus")).toBe(true);

    // Emit 55 events through the store's MAX_PLUGIN_EVENTS=50 ring slice: every single event is delivered exactly once.
    for (let i = 0; i < 55; i += 1) {
      const evt: PluginLiveEvent = {
        pluginId: "focus",
        topic: `tick-${i}`,
        payload: { i },
        emittedAt: `2026-12-28T00:00:${String(i).padStart(2, "0")}Z`,
      };
      store.getState().applyPluginEvent(evt);
    }

    expect(seen).toHaveLength(55);
    expect(seen[0]).toBe("tick-0:2026-12-28T00:00:00Z");
    expect(seen[54]).toBe("tick-54:2026-12-28T00:00:54Z");

    // Replacing the array reference without new events does not re-emit prior events.
    store.setState((s) => ({ pluginEvents: [...s.pluginEvents] }));
    expect(seen).toHaveLength(55);

    unbind();
    store.getState().dispose();
  });

  it("lazily activates built-in extensions by slot/route event, syncs server enablement, and preserves slot overrides", async () => {
    const kernel = createDesktopKernel();

    // Eager focus activates immediately; all other built-in extensions remain lazy until triggered.
    expect(kernel.isPluginActivated("focus")).toBe(true);
    for (const lazyId of [
      "agents",
      "health",
      "briefings",
      "memory",
      "perceive",
      "wake",
      "jisr",
      "dark",
      "browser",
      "calendar",
      "cloud-vm",
      "diary",
      "jobq",
      "lab",
      "compact",
      "onboarding",
      "routines",
      "tasks",
      "theme",
    ] as const) {
      expect(kernel.isPluginActivated(lazyId)).toBe(false);
    }

    // Server plugin disablement prevents lazy activation until re-enabled.
    const makeDesc = (id: string, enabled: boolean): PluginDescriptor => ({
      id,
      name: id,
      version: "0.1.0",
      description: id,
      enabled,
      defaultEnabled: true,
      capabilities: [],
      hooks: [],
      migrations: [],
      uiSlots: [],
      health: { status: enabled ? "healthy" : "disabled", consecutiveFailures: 0, totalFailures: 0 },
    });
    kernel.syncServerPlugins([
      makeDesc("focus", true),
      makeDesc("memory", true),
      makeDesc("dark", true),
      makeDesc("browser", true),
      makeDesc("calendar", true),
      makeDesc("cloud-vm", true),
      makeDesc("diary", true),
      makeDesc("lab", true),
      makeDesc("health", true),
      makeDesc("briefings", true),
      makeDesc("perceive", false),
      makeDesc("wake", true),
      makeDesc("jisr", true),
      makeDesc("tasks", true),
      makeDesc("compact", true),
      makeDesc("onboarding", true),
      makeDesc("routines", true),
      makeDesc("theme", true),
    ]);
    expect(kernel.isPluginEnabled("perceive")).toBe(false);

    // Explicit test slot override before lazy activation must activate cleanly without clobbering.
    const overrideLoader = () => Promise.resolve({ default: () => null });
    kernel.registerSlot("briefings", "briefings-settings", overrideLoader);
    await waitFor(() => {
      expect(kernel.isPluginActivated("briefings")).toBe(true);
      expect(
        kernel
          .resolveSlots("settings_panel")
          .find((slot) => slot.pluginId === "briefings" && slot.declaration.slotId === "briefings-settings")?.loader,
      ).toBe(overrideLoader);
    });

    // Activating sidebar_section activates health, memory, onboarding, and tasks (briefings already active),
    // without activating wake/jisr/perceive/compact/routines/theme/lab.
    expect(await kernel.activateForEvent("onSlot:sidebar_section")).toEqual(["health", "memory", "onboarding", "tasks"]);
    expect(kernel.isPluginActivated("health")).toBe(true);
    expect(kernel.isPluginActivated("memory")).toBe(true);
    expect(kernel.isPluginActivated("onboarding")).toBe(true);
    expect(kernel.isPluginActivated("tasks")).toBe(true);
    expect(kernel.isPluginActivated("lab")).toBe(false);
    expect(kernel.isPluginActivated("wake")).toBe(false);
    expect(kernel.isPluginActivated("jisr")).toBe(false);
    expect(kernel.isPluginActivated("perceive")).toBe(false);

    // Activating settings_panel activates enabled lazy extensions and skips disabled perceive.
    expect(await kernel.activateForEvent("onSlot:settings_panel")).toEqual(["wake", "jisr", "compact", "routines", "theme"]);
    expect(kernel.isPluginActivated("wake")).toBe(true);
    expect(kernel.isPluginActivated("jisr")).toBe(true);
    expect(kernel.isPluginActivated("compact")).toBe(true);
    expect(kernel.isPluginActivated("routines")).toBe(true);
    expect(kernel.isPluginActivated("theme")).toBe(true);
    expect(kernel.isPluginActivated("perceive")).toBe(false);

    // Re-enabling perceive allows subsequent activation.
    kernel.syncServerPlugins([makeDesc("perceive", true)]);
    expect(kernel.isPluginEnabled("perceive")).toBe(true);
    expect(await kernel.activateForEvent("onSlot:settings_panel")).toEqual(["perceive"]);
    expect(kernel.isPluginActivated("perceive")).toBe(true);
  });

  it.each([
    "agents",
    "focus",
    "health",
    "briefings",
    "memory",
    "perceive",
    "wake",
    "jisr",
    "dark",
    "browser",
    "calendar",
    "cloud-vm",
    "diary",
    "jobq",
    "lab",
    "compact",
    "onboarding",
    "routines",
    "tasks",
    "theme",
  ] as const)("satisfies the delete-one-extension invariant when %s is unregistered individually", async (extensionId) => {
    const kernel = createDesktopKernel();
    const allIds = [
      "agents",
      "focus",
      "health",
      "briefings",
      "memory",
      "perceive",
      "wake",
      "jisr",
      "dark",
      "browser",
      "calendar",
      "cloud-vm",
      "diary",
      "jobq",
      "lab",
      "compact",
      "onboarding",
      "routines",
      "tasks",
      "theme",
    ] as const;
    const allSlotKinds: readonly ClientSlotKind[] = [
      "tab_bar",
      "sidebar_section",
      "right_rail",
      "settings_panel",
      "task_badge",
      "command_palette",
      "chat_message_action",
      "chat_header_action",
      "composer_action",
    ];

    if (!kernel.isPluginEnabled(extensionId)) {
      kernel.enablePlugin(extensionId);
    }
    if (!kernel.isPluginActivated(extensionId)) {
      expect(await kernel.activatePlugin(extensionId)).toBe(true);
    }
    const probeTopic = extensionId === "onboarding" ? "onboarding_changed" : "probe";
    if (extensionId === "agents") {
      expect(kernel.resolveRoute(TEAMMATES_PAGE_ROUTE_ID)).toBeDefined();
    } else if (extensionId === "calendar") {
      expect(kernel.resolveRoute(CALENDAR_PAGE_ROUTE_ID)).toBeDefined();
    } else if (extensionId === "jobq") {
      expect(kernel.resolveRoute(JOBQ_BOARD_ROUTE_ID)).toBeDefined();
    } else if (extensionId === "lab") {
      expect(kernel.resolveRoute(LAB_PAGE_ROUTE_ID)).toBeDefined();
    } else {
      expect(kernel.emitEvent({ topic: probeTopic, pluginId: extensionId })).toBe(1);
    }
    if (extensionId === "browser") {
      expect(kernel.resolveRoute(BROWSER_PAGE_ROUTE_ID)).toBeDefined();
    }
    if (extensionId === "diary") {
      expect(kernel.resolveRoute(DIARY_PAGE_ROUTE_ID)).toBeDefined();
      expect(kernel.resolveRoute(DIARY_QUICK_NOTE_ROUTE_ID)).toBeDefined();
    }
    if (extensionId === "memory") {
      expect(kernel.resolveRoute(MEMORY_PAGE_ROUTE_ID)).toBeDefined();
    }
    if (extensionId === "onboarding") {
      expect(kernel.resolveRoute(ONBOARDING_PAGE_ROUTE_ID)).toBeDefined();
    }
    expect(kernel.unregisterPlugin(extensionId)).toBe(true);
    expect(kernel.unregisterPlugin(extensionId)).toBe(false);

    expect(kernel.listPlugins().map((entry) => entry.manifest.id)).toEqual(allIds.filter((id) => id !== extensionId));
    for (const kind of allSlotKinds) {
      expect(kernel.resolveSlots(kind).filter((slot) => slot.pluginId === extensionId)).toEqual([]);
    }
    expect(kernel.resolveContributions("work_strip.room_focus").filter((c) => c.pluginId === extensionId)).toEqual([]);
    expect(kernel.emitEvent({ topic: probeTopic, pluginId: extensionId })).toBe(0);
    if (extensionId === "agents") {
      expect(kernel.resolveRoute(TEAMMATES_PAGE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "browser") {
      expect(kernel.resolveRoute(BROWSER_PAGE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "calendar") {
      expect(kernel.resolveRoute(CALENDAR_PAGE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "diary") {
      expect(kernel.resolveRoute(DIARY_PAGE_ROUTE_ID)).toBeUndefined();
      expect(kernel.resolveRoute(DIARY_QUICK_NOTE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "jobq") {
      expect(kernel.resolveRoute(JOBQ_BOARD_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "lab") {
      expect(kernel.resolveRoute(LAB_PAGE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "memory") {
      expect(kernel.resolveRoute(MEMORY_PAGE_ROUTE_ID)).toBeUndefined();
    }
    if (extensionId === "onboarding") {
      expect(kernel.resolveRoute(ONBOARDING_PAGE_ROUTE_ID)).toBeUndefined();
    }
  });

  it("maps server notes/hands/provisioning enablement onto diary/browser/cloud-vm and routes aliases via HostNavigation", () => {
    const store = createWorkspaceStore({ demoMode: null });
    const kernel = createDesktopKernel({ services: { store } });
    const unbind = bindDesktopKernelLifecycle(store, { kernel, emitBoot: false });

    const nav = kernel.getService(HOST_NAVIGATION_TOKEN);
    nav?.openRoute("browser");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: BROWSER_PAGE_ROUTE_ID });
    nav?.openRoute("calendar");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: CALENDAR_PAGE_ROUTE_ID });
    nav?.openRoute("diary");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: DIARY_PAGE_ROUTE_ID });
    nav?.openRoute("note");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: DIARY_QUICK_NOTE_ROUTE_ID });
    nav?.openRoute("lab");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: LAB_PAGE_ROUTE_ID });
    nav?.openRoute("memory");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: MEMORY_PAGE_ROUTE_ID });
    nav?.openRoute("onboarding");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID });
    nav?.openRoute("setup");
    expect(store.getState().route).toEqual({ kind: "extension", routeId: ONBOARDING_PAGE_ROUTE_ID });

    const makeServerDesc = (id: string, enabled: boolean): PluginDescriptor => ({
      id,
      name: id,
      version: "0.1.0",
      description: id,
      enabled,
      defaultEnabled: true,
      capabilities: [],
      hooks: [],
      migrations: [],
      uiSlots: [],
      health: { status: enabled ? "healthy" : "disabled", consecutiveFailures: 0, totalFailures: 0 },
    });

    store.setState({
      plugins: [makeServerDesc("notes", false), makeServerDesc("hands", false), makeServerDesc("provisioning", false)],
      pluginsLoaded: true,
    });
    expect(kernel.isPluginEnabled("diary")).toBe(false);
    expect(kernel.isPluginEnabled(BROWSER_PLUGIN_ID)).toBe(false);
    expect(kernel.isPluginEnabled(CLOUD_VM_PLUGIN_ID)).toBe(false);

    store.setState({
      plugins: [makeServerDesc("notes", true), makeServerDesc("hands", true), makeServerDesc("provisioning", true)],
      pluginsLoaded: true,
    });
    expect(kernel.isPluginEnabled("diary")).toBe(true);
    expect(kernel.isPluginEnabled(BROWSER_PLUGIN_ID)).toBe(true);
    expect(kernel.isPluginEnabled(CLOUD_VM_PLUGIN_ID)).toBe(true);

    unbind();
    store.getState().dispose();
  });

  it("satisfies the delete-one-extension invariant when all 8 extensions are unregistered or kernel is null", async () => {
    const kernel = resetDesktopKernelForTests();
    const store = createWorkspaceStore({ demoMode: null });
    const makeDesc = (id: string, name: string, uiSlots: PluginDescriptor["uiSlots"]): PluginDescriptor => ({
      id,
      name,
      version: "0.1.0",
      description: `${name} extension`,
      enabled: true,
      defaultEnabled: true,
      capabilities: [],
      hooks: [],
      migrations: [],
      uiSlots,
      health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
    });
    const descriptors: PluginDescriptor[] = [
      makeDesc("focus", "Focus", [{ slot: "chat.rightRail", slotId: "focus-stack-rail", title: "Focus", priority: 80 }]),
      makeDesc("health", "Health", [{ slot: "sidebar.section", slotId: "health-sidebar", title: "Health", priority: 40 }]),
      makeDesc("briefings", "Briefings", [{ slot: "settings.panel", slotId: "briefings-settings", title: "Briefings", priority: 55 }]),
      makeDesc("memory", "Memory", [{ slot: "settings.panel", slotId: "memory-settings", title: "Memory", priority: 60 }]),
      makeDesc("perceive", "Perceive", [{ slot: "settings.panel", slotId: "perceive-settings", title: "Perceive", priority: 50 }]),
      makeDesc("wake", "Wake", [{ slot: "settings.panel", slotId: "wake-settings", title: "Wake", priority: 45 }]),
      makeDesc("jisr", "Jisr", [{ slot: "settings.panel", slotId: "jisr-settings", title: "Jisr", priority: 40 }]),
      makeDesc("dark", "Dark Room Policy", []),
    ];
    store.setState({ connectionMode: "preview", plugins: descriptors, pluginsLoaded: true });

    for (const id of ["focus", "health", "briefings", "memory", "perceive", "wake", "jisr", "dark"] as const) {
      expect(kernel.unregisterPlugin(id)).toBe(true);
    }

    const slotKinds: readonly ClientSlotKind[] = [
      "tab_bar",
      "sidebar_section",
      "right_rail",
      "settings_panel",
      "task_badge",
      "command_palette",
      "chat_message_action",
      "chat_header_action",
      "composer_action",
    ];
    for (const kind of slotKinds) {
      expect(kernel.resolveSlots(kind)).toEqual([]);
    }
    expect(kernel.resolveContributions("work_strip.room_focus")).toEqual([]);
    for (const id of ["focus", "health", "briefings", "memory", "perceive", "wake", "jisr", "dark"] as const) {
      expect(kernel.emitEvent({ topic: "probe", pluginId: id })).toBe(0);
    }

    function FocusStateProbe() {
      const focusState = useKernelRoomFocusState(1, true);
      return createElement("div", null, createElement("span", { "data-testid": "focus-state" }, focusState === null ? "null" : "present"));
    }

    const { container } = render(
      createElement(
        WorkspaceStoreProvider,
        { value: store },
        createElement(PluginSlot, { slot: "chat.rightRail", context: { roomId: 1 } }),
        createElement(PluginSlot, { slot: "sidebar.section" }),
        createElement(PluginSlot, { slot: "settings.panel" }),
        createElement(FocusStateProbe),
      ),
    );
    expect(screen.queryByTestId("plugin-slot-chat.rightRail")).not.toBeInTheDocument();
    expect(screen.queryByTestId("plugin-slot-sidebar.section")).not.toBeInTheDocument();
    expect(screen.queryByTestId("plugin-slot-settings.panel")).not.toBeInTheDocument();
    expect(screen.getByTestId("focus-state")).toHaveTextContent("null");

    // Kernel absent (pre-boot): slots and work strip stay safe and mount reactively once kernel is attached.
    act(() => {
      setDesktopKernel(null);
    });
    expect(container.querySelector("[data-testid='plugin-slot-chat.rightRail']")).toBeNull();

    const restored = createDesktopKernel();
    act(() => {
      setDesktopKernel(restored);
    });
    await waitFor(() => {
      expect(screen.getByTestId("plugin-slot-chat.rightRail")).toBeInTheDocument();
      expect(screen.getByTestId("plugin-slot-sidebar.section")).toBeInTheDocument();
      expect(screen.getByTestId("plugin-slot-settings.panel")).toBeInTheDocument();
    });

    store.getState().dispose();
  });

  it("binds HOST_UI_TOKEN by default, routes notify through desktopToastSink with tone mapping, and supports overrides", () => {
    const kernel = createDesktopKernel();
    const ui = kernel.getService(HOST_UI_TOKEN);
    expect(ui).toBeDefined();

    // No sink registered yet: notify is a safe no-op.
    expect(() => ui?.notify({ title: "Ignored" })).not.toThrow();

    const firstReceived: DesktopToastInput[] = [];
    const secondReceived: DesktopToastInput[] = [];
    const unregisterFirst = registerDesktopToastSink((input) => firstReceived.push(input));

    ui?.notify({ title: "Neutral note", body: "Details", tone: "neutral", durationMs: 2500 });
    ui?.notify({ title: "Default tone" });
    ui?.notify({ title: "Saved", tone: "success" });
    ui?.notify({ title: "Heads up", tone: "warn" });
    ui?.notify({ title: "Failed", tone: "danger" });

    expect(firstReceived).toEqual([
      { title: "Neutral note", description: "Details", tone: "info", durationMs: 2500 },
      { title: "Default tone", tone: "info" },
      { title: "Saved", tone: "success" },
      { title: "Heads up", tone: "warn" },
      { title: "Failed", tone: "danger" },
    ]);

    // Stale unregister must not clear a newer active sink.
    const unregisterSecond = registerDesktopToastSink((input) => secondReceived.push(input));
    unregisterFirst();
    ui?.notify({ title: "Still routed", tone: "success" });
    expect(firstReceived).toHaveLength(5);
    expect(secondReceived).toEqual([{ title: "Still routed", tone: "success" }]);

    unregisterSecond();
    ui?.notify({ title: "After unregister" });
    expect(secondReceived).toHaveLength(1);

    // Custom services.ui override replaces the default binding.
    const customUi = createNoopHostUi();
    const customKernel = createDesktopKernel({ services: { ui: customUi } });
    expect(customKernel.getService(HOST_UI_TOKEN)).toBe(customUi);
  });

  it("handles HOST_UI_TOKEN confirm, copyText, openExternal fallbacks, errors, and ToastProvider integration", async () => {
    const confirmSpy = vi
      .spyOn(window, "confirm")
      .mockReturnValueOnce(true)
      .mockReturnValueOnce(false)
      .mockImplementationOnce(() => {
        throw new Error("blocked");
      });
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValueOnce(undefined).mockRejectedValueOnce(new Error("denied"));
    const originalClipboard = Object.getOwnPropertyDescriptor(navigator, "clipboard");
    Object.defineProperty(navigator, "clipboard", { configurable: true, value: { writeText } });

    const originalBridge = window.opensecond;
    const bridgeOpenExternal = vi
      .fn<(url: string) => Promise<boolean>>()
      .mockResolvedValueOnce(true)
      .mockRejectedValueOnce(new Error("ipc"));
    window.opensecond = {
      shell: { openExternal: bridgeOpenExternal },
    } as unknown as typeof window.opensecond;
    const windowOpenSpy = vi.spyOn(window, "open").mockReturnValue(null);

    try {
      const ui = createDesktopHostUi();

      await expect(ui.confirm({ title: "Delete?", message: "Cannot undo." })).resolves.toBe(true);
      expect(confirmSpy).toHaveBeenCalledWith("Delete?\n\nCannot undo.");
      await expect(ui.confirm({ title: "Proceed?" })).resolves.toBe(false);
      expect(confirmSpy).toHaveBeenCalledWith("Proceed?");
      await expect(ui.confirm({ title: "Throws" })).resolves.toBe(false);

      await expect(ui.copyText("hello")).resolves.toBe(true);
      expect(writeText).toHaveBeenCalledWith("hello");
      await expect(ui.copyText("nope")).resolves.toBe(false);

      Object.defineProperty(navigator, "clipboard", { configurable: true, value: undefined });
      await expect(ui.copyText("missing")).resolves.toBe(false);

      await expect(ui.openExternal("https://opensecond.ai")).resolves.toBe(true);
      expect(bridgeOpenExternal).toHaveBeenCalledWith("https://opensecond.ai");
      await expect(ui.openExternal("https://opensecond.ai/fail")).resolves.toBe(false);

      // Browser fallback bridge when Electron bridge is absent.
      window.opensecond = undefined;
      await expect(ui.openExternal("https://example.com/docs")).resolves.toBe(true);
      expect(windowOpenSpy).toHaveBeenCalledWith("https://example.com/docs", "_blank", "noopener,noreferrer");
      await expect(ui.openExternal("javascript:alert(1)")).resolves.toBe(false);

      // Explicit per-method options override defaults.
      const notified: DesktopToastInput[] = [];
      const overridden = createDesktopHostUi({
        confirm: () => true,
        notify: (input) => notified.push(input),
        copyText: () => true,
        openExternal: () => true,
      });
      await expect(overridden.confirm({ title: "Override" })).resolves.toBe(true);
      overridden.notify({ title: "Notice", body: "Body", tone: "neutral" });
      expect(notified).toEqual([{ title: "Notice", description: "Body", tone: "info" }]);
      await expect(overridden.copyText("x")).resolves.toBe(true);
      await expect(overridden.openExternal("https://example.com")).resolves.toBe(true);

      // ToastProvider mounts and unmounts the active sink cleanly.
      const kernel = createDesktopKernel();
      const { unmount } = render(createElement(ToastProvider, null, createElement("div", null, "body")));
      act(() => {
        kernel.getService(HOST_UI_TOKEN)?.notify({ title: "Mounted toast", body: "Via HOST_UI_TOKEN", tone: "warn" });
      });
      expect(screen.getByText("Mounted toast")).toBeInTheDocument();
      expect(screen.getByText("Via HOST_UI_TOKEN")).toBeInTheDocument();
      unmount();
      expect(() => kernel.getService(HOST_UI_TOKEN)?.notify({ title: "After unmount" })).not.toThrow();
    } finally {
      window.opensecond = originalBridge;
      confirmSpy.mockRestore();
      windowOpenSpy.mockRestore();
      if (originalClipboard) {
        Object.defineProperty(navigator, "clipboard", originalClipboard);
      } else {
        delete (navigator as { clipboard?: unknown }).clipboard;
      }
    }
  });
});
