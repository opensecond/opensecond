import { createElement } from "react";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import {
  HOST_HTTP_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientSlotKind,
} from "@opensecond/client-kernel";
import { createClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ApiTransport } from "@/api/client/transport.ts";
import type { PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import { useKernelRoomFocusState, useWorkStripItems } from "@/features/workStrip/workStripItems.ts";
import { WorkspaceStoreProvider } from "@/state/WorkspaceContext.tsx";
import { desktopPerf } from "@/state/clientPerf.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  DESKTOP_PERF_TOKEN,
  DESKTOP_STORE_TOKEN,
  PluginSlot,
  bindDesktopKernelLifecycle,
  clearPluginSlotRegistry,
  createDesktopHostHttp,
  createDesktopKernel,
  getPluginSlotComponent,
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

  it("registers host SDK tokens, default focus/health slots, work_strip contribution, and event error accounting", () => {
    const perf = createClientPerfBuffer({ capacity: 16 });
    const kernel = createDesktopKernel({ services: { perf } });

    expect(kernel.hasService(HOST_HTTP_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_STORAGE_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_NAVIGATION_TOKEN)).toBe(true);

    expect(kernel.resolveSlots("right_rail").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-stack-rail:80",
    ]);
    expect(kernel.resolveSlots("task_badge").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-task-badge:80",
    ]);
    expect(kernel.resolveSlots("command_palette").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-commands:80",
    ]);
    expect(kernel.resolveSlots("settings_panel").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "focus:focus-settings:60",
      "health:health-settings:55",
    ]);
    expect(kernel.resolveSlots("sidebar_section").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "health:health-sidebar:40",
    ]);
    expect(kernel.resolveContributions("work_strip.room_focus")).toHaveLength(1);
    expect(kernel.resolveContributions("work_strip.room_focus")[0]?.pluginId).toBe("focus");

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

  it("satisfies the delete-one-extension invariant when focus and health are unregistered or kernel is null", async () => {
    const kernel = resetDesktopKernelForTests();
    const store = createWorkspaceStore({ demoMode: null });
    const descriptors: PluginDescriptor[] = [
      {
        id: "focus",
        name: "Focus",
        version: "0.1.0",
        description: "Focus extension",
        enabled: true,
        defaultEnabled: true,
        capabilities: [],
        hooks: [],
        migrations: [],
        uiSlots: [{ slot: "chat.rightRail", slotId: "focus-stack-rail", title: "Focus", priority: 80 }],
        health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
      },
      {
        id: "health",
        name: "Health",
        version: "0.1.0",
        description: "Health extension",
        enabled: true,
        defaultEnabled: true,
        capabilities: [],
        hooks: [],
        migrations: [],
        uiSlots: [{ slot: "sidebar.section", slotId: "health-sidebar", title: "Health", priority: 40 }],
        health: { status: "healthy", consecutiveFailures: 0, totalFailures: 0 },
      },
    ];
    store.setState({ connectionMode: "preview", plugins: descriptors, pluginsLoaded: true });

    expect(kernel.unregisterPlugin("focus")).toBe(true);
    expect(kernel.unregisterPlugin("health")).toBe(true);

    const slotKinds: readonly ClientSlotKind[] = ["right_rail", "task_badge", "command_palette", "settings_panel", "sidebar_section"];
    for (const kind of slotKinds) {
      expect(kernel.resolveSlots(kind)).toEqual([]);
    }
    expect(kernel.resolveContributions("work_strip.room_focus")).toEqual([]);
    expect(kernel.emitEvent({ topic: "stack_updated", pluginId: "focus", payload: { roomId: 1 } })).toBe(0);
    expect(kernel.emitEvent({ topic: "health_synced", pluginId: "health", payload: { daysSaved: 1 } })).toBe(0);

    function WorkStripProbe() {
      const focusState = useKernelRoomFocusState(1, true);
      const { items } = useWorkStripItems(1);
      return createElement(
        "div",
        null,
        createElement("span", { "data-testid": "focus-state" }, focusState === null ? "null" : "present"),
        createElement("span", { "data-testid": "has-frame" }, String(items.some((item) => item.kind === "frame"))),
      );
    }

    const { container } = render(
      createElement(
        WorkspaceStoreProvider,
        { value: store },
        createElement(PluginSlot, { slot: "chat.rightRail", context: { roomId: 1 } }),
        createElement(PluginSlot, { slot: "sidebar.section" }),
        createElement(WorkStripProbe),
      ),
    );
    expect(screen.queryByTestId("plugin-slot-chat.rightRail")).not.toBeInTheDocument();
    expect(screen.queryByTestId("plugin-slot-sidebar.section")).not.toBeInTheDocument();
    expect(screen.getByTestId("focus-state")).toHaveTextContent("null");
    expect(screen.getByTestId("has-frame")).toHaveTextContent("false");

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
    });

    store.getState().dispose();
  });
});
