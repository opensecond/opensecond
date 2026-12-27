import type { ClientLifecycleEvent, ClientPlugin } from "@opensecond/client-kernel";
import { createClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { afterEach, describe, expect, it, vi } from "vitest";
import { desktopPerf } from "@/state/clientPerf.ts";
import { createWorkspaceStore } from "@/state/workspaceStore.ts";
import {
  DESKTOP_PERF_TOKEN,
  DESKTOP_STORE_TOKEN,
  bindDesktopKernelLifecycle,
  clearPluginSlotRegistry,
  createDesktopKernel,
  getPluginSlotComponent,
  registerPluginSlotComponent,
  resetDesktopKernelForTests,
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
});
