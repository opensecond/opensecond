import {
  HOST_HTTP_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  ManifestValidationError,
  createMemoryHostStorage,
  validateClientManifest,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientPluginManifest,
  type HostNavigation,
} from "@opensecond/client-kernel";
import { BROWSER_ROUTE_ID } from "@opensecond/ext-browser";
import { LIVE_SCREEN_ROUTE_ID } from "@opensecond/ext-cloud-vm";
import { DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID } from "@opensecond/ext-diary";
import { FOCUS_ROUTE_ID, FOCUS_WORK_STRIP_CONTRIBUTION_POINT } from "@opensecond/ext-focus";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand/vanilla";
import type { OpenSecondApi } from "@/api";
import type { OpenSecondHttp } from "@/api/http";
import type { NetworkLinkKind } from "@/connect/networkMonitor";
import { foregroundEvery, type HealthState } from "@/health/sharing";
import { setLogSink, type LogSink } from "@/log";
import type { PushState } from "@/push/registration";
import { createConnectionStore } from "@/state/connection";
import type { FallbackState } from "@/state/fallback";
import type { PrefsState } from "@/state/prefs";
import { createRoomSyncStore } from "@/state/roomSync";
import type { SessionState } from "@/state/session";
import type { ThemeState } from "@/state/theme";
import type { SyncEngine } from "@/sync";
import {
  BUILT_IN_MOBILE_PLUGINS,
  attachMobileLifecycleObservers,
  bindMobileServices,
  createMobileHostHttp,
  createMobileKernel,
  dispatchMobileLifecycle,
  initMobileKernel,
  mobileKernel,
  resetMobileKernelForTests,
  toClientNetworkLink,
} from "./kernel";
import {
  MOBILE_API_TOKEN,
  MOBILE_CONNECTION_TOKEN,
  MOBILE_HEALTH_TOKEN,
  MOBILE_LIVE_ACTIVITIES_TOKEN,
  MOBILE_PREFS_TOKEN,
  MOBILE_PUSH_TOKEN,
  MOBILE_SESSION_TOKEN,
  MOBILE_SYNC_ENGINE_TOKEN,
  MOBILE_THEME_TOKEN,
  type MobileLiveActivitiesService,
  type MobileServices,
} from "./tokens";

const EXPECTED_PLUGIN_IDS = [
  "settings",
  "rooms",
  "chat",
  "threads",
  "needs-you",
  "diary",
  "health",
  "focus",
  "ops",
  "cloud-vm",
  "browser",
  "agents",
] as const;

function makeMockServices() {
  const healthStart = vi.fn(async () => undefined);
  const healthSync = vi.fn(async (_within?: number) => undefined);
  const healthStore = createStore<HealthState>()(() => ({
    available: true,
    on: true,
    sentAt: 1234,
    error: "temporary error",
    sending: false,
    start: healthStart,
    turnOn: vi.fn(async () => undefined),
    turnOff: vi.fn(async () => undefined),
    sync: healthSync,
  }));

  const services: MobileServices = {
    api: {} as OpenSecondApi,
    syncEngine: {} as SyncEngine,
    session: createStore<SessionState>()(() => ({ status: "signedOut", serverUrl: null, device: null }) as SessionState),
    connection: createConnectionStore(),
    prefs: createStore<PrefsState>()(() => ({}) as PrefsState),
    theme: createStore<ThemeState>()(() => ({}) as ThemeState),
    push: createStore<PushState>()(() => ({ permission: null, registered: false, error: null, sync: vi.fn(async () => undefined) })),
    health: healthStore,
    liveActivities: {
      start: vi.fn(async () => undefined),
      reset: vi.fn(),
      sync: vi.fn(async () => undefined),
    } as MobileLiveActivitiesService,
  };

  return { services, healthStore, healthStart, healthSync };
}

function makeTestPlugin(id: string, overrides: Partial<ClientPluginManifest> = {}, hooks: ClientPlugin["hooks"] = {}): ClientPlugin {
  return {
    manifest: {
      id,
      name: `Plugin ${id}`,
      version: "0.1.0",
      description: `Test plugin ${id}`,
      platforms: ["mobile"],
      capabilities: ["lifecycle"],
      ...overrides,
    },
    hooks,
  };
}

let prevLogSink: LogSink | null = null;
const logged: { where: string; cause: unknown }[] = [];

beforeEach(() => {
  logged.length = 0;
  prevLogSink = setLogSink((where, cause) => {
    logged.push({ where, cause });
  });
  resetMobileKernelForTests();
});

afterEach(() => {
  if (prevLogSink) {
    setLogSink(prevLogSink);
    prevLogSink = null;
  }
});

describe("mobile microkernel plugin host", () => {
  it("registers all 12 built-in plugins with valid unique mobile manifests", () => {
    expect(BUILT_IN_MOBILE_PLUGINS).toHaveLength(12);
    const records = mobileKernel.listPlugins();
    expect(records.map((r) => r.manifest.id)).toEqual([...EXPECTED_PLUGIN_IDS]);

    const seenIds = new Set<string>();
    for (const record of records) {
      expect(() => validateClientManifest(record.manifest)).not.toThrow();
      expect(seenIds.has(record.manifest.id)).toBe(false);
      seenIds.add(record.manifest.id);
      expect(record.manifest.platforms).toContain("mobile");
      expect(record.enabled).toBe(true);
    }
  });

  it("rejects invalid plugin manifests via ManifestValidationError", () => {
    expect(() =>
      createMobileKernel({
        plugins: [makeTestPlugin("Bad_Id")],
      }),
    ).toThrow(ManifestValidationError);

    expect(() =>
      createMobileKernel({
        plugins: [
          makeTestPlugin("missing-cap", {
            capabilities: ["lifecycle"],
            uiSlots: [{ slot: "settings_panel", slotId: "s", title: "S", priority: 1 }],
          }),
        ],
      }),
    ).toThrow(ManifestValidationError);
  });

  it("boots custom plugins in topological dependency order and rejects cyclic or missing deps", async () => {
    const order: string[] = [];
    const kernel = createMobileKernel({
      plugins: [
        makeTestPlugin("grandchild", { dependsOn: ["child"] }, { onBoot: () => void order.push("grandchild") }),
        makeTestPlugin("child", { dependsOn: ["parent"] }, { onBoot: () => void order.push("child") }),
        makeTestPlugin("parent", {}, { onBoot: () => void order.push("parent") }),
      ],
    });

    const result = await kernel.dispatchLifecycle({ type: "boot", serverId: "srv-1" });
    expect(order).toEqual(["parent", "child", "grandchild"]);
    expect(result.ok).toEqual(["parent", "child", "grandchild"]);
    expect(result.failed).toEqual([]);

    const cyclic = createMobileKernel({
      plugins: [makeTestPlugin("alpha", { dependsOn: ["beta"] }), makeTestPlugin("beta", { dependsOn: ["alpha"] })],
    });
    await expect(cyclic.dispatchLifecycle({ type: "boot", serverId: null })).rejects.toThrow(/Circular/);

    const missing = createMobileKernel({
      plugins: [makeTestPlugin("orphan", { dependsOn: ["ghost"] })],
    });
    await expect(missing.dispatchLifecycle({ type: "boot", serverId: null })).rejects.toThrow(/unregistered plugin "ghost"/);
  });

  it("binds and resolves all 9 typed DI service tokens and throws for missing required services", () => {
    expect(() => mobileKernel.requireService(MOBILE_API_TOKEN)).toThrow(/mobile\.api/);
    expect(mobileKernel.hasService(MOBILE_HEALTH_TOKEN)).toBe(false);
    expect(mobileKernel.getService(MOBILE_THEME_TOKEN)).toBeUndefined();

    const { services } = makeMockServices();
    initMobileKernel(services);

    expect(mobileKernel.requireService(MOBILE_API_TOKEN)).toBe(services.api);
    expect(mobileKernel.requireService(MOBILE_SYNC_ENGINE_TOKEN)).toBe(services.syncEngine);
    expect(mobileKernel.requireService(MOBILE_SESSION_TOKEN)).toBe(services.session);
    expect(mobileKernel.requireService(MOBILE_CONNECTION_TOKEN)).toBe(services.connection);
    expect(mobileKernel.requireService(MOBILE_PREFS_TOKEN)).toBe(services.prefs);
    expect(mobileKernel.requireService(MOBILE_THEME_TOKEN)).toBe(services.theme);
    expect(mobileKernel.requireService(MOBILE_PUSH_TOKEN)).toBe(services.push);
    expect(mobileKernel.requireService(MOBILE_HEALTH_TOKEN)).toBe(services.health);
    expect(mobileKernel.requireService(MOBILE_LIVE_ACTIVITIES_TOKEN)).toBe(services.liveActivities);

    const isolated = createMobileKernel({ plugins: [] });
    bindMobileServices(isolated, { health: services.health });
    expect(isolated.hasService(MOBILE_HEALTH_TOKEN)).toBe(true);
    expect(isolated.hasService(MOBILE_API_TOKEN)).toBe(false);
  });

  it("dispatches all 6 lifecycle events and wires health boot, foreground, and sign_out hooks", async () => {
    const { services, healthStore, healthStart, healthSync } = makeMockServices();
    initMobileKernel(services);

    const events: ClientLifecycleEvent[] = [
      { type: "boot", serverId: "srv-a" },
      { type: "foreground" },
      { type: "background" },
      { type: "network_change", online: true, link: "wifi" },
      { type: "server_change", previousServerId: "srv-a", serverId: "srv-b" },
      { type: "sign_out", previousServerId: "srv-b" },
    ];

    for (const event of events) {
      const result = await dispatchMobileLifecycle(event);
      expect(result.failed).toEqual([]);
    }

    expect(healthStart).toHaveBeenCalledOnce();
    expect(healthSync).toHaveBeenCalledOnce();
    expect(healthSync).toHaveBeenCalledWith(foregroundEvery);
    expect(healthStore.getState().on).toBe(true);
    expect(healthStore.getState().error).toBeNull();
    expect(healthStore.getState().sentAt).toBeNull();

    healthStart.mockClear();
    healthSync.mockClear();
    mobileKernel.disablePlugin("health");
    await dispatchMobileLifecycle({ type: "boot", serverId: "srv-c" });
    await dispatchMobileLifecycle({ type: "foreground" });
    expect(healthStart).not.toHaveBeenCalled();
    expect(healthSync).not.toHaveBeenCalled();
  });

  it("isolates throwing sync and rejecting async plugin hooks without affecting siblings", async () => {
    const ran: string[] = [];
    const syncBoom = new Error("sync boom");
    const asyncBoom = new Error("async boom");

    const kernel = createMobileKernel({
      plugins: [
        makeTestPlugin("before", {}, { onForeground: () => void ran.push("before") }),
        makeTestPlugin(
          "sync-fail",
          {},
          {
            onForeground: () => {
              ran.push("sync-fail");
              throw syncBoom;
            },
          },
        ),
        makeTestPlugin(
          "async-fail",
          {},
          {
            onForeground: async () => {
              ran.push("async-fail");
              await Promise.reject(asyncBoom);
            },
          },
        ),
        makeTestPlugin("after", {}, { onForeground: () => void ran.push("after") }),
      ],
    });

    const result = await kernel.dispatchLifecycle({ type: "foreground" });
    expect(ran).toEqual(["before", "sync-fail", "async-fail", "after"]);
    expect(result.ok).toEqual(["before", "after"]);
    expect(result.failed).toEqual([
      { pluginId: "sync-fail", error: syncBoom },
      { pluginId: "async-fail", error: asyncBoom },
    ]);
    expect(logged).toEqual([
      { where: "plugin:sync-fail:foreground", cause: syncBoom },
      { where: "plugin:async-fail:foreground", cause: asyncBoom },
    ]);
  });

  it("notifies subscribers on enable/disable toggles and orders built-in slots by descending priority", () => {
    const listener = vi.fn();
    const unsub = mobileKernel.subscribe(listener);
    const v0 = mobileKernel.getVersion();

    expect(mobileKernel.resolveSlots("settings_panel").map((s) => s.pluginId)).toEqual(["settings", "health", "focus"]);
    expect(mobileKernel.resolveSlots("sidebar_section").map((s) => s.pluginId)).toEqual(["rooms", "agents", "diary"]);
    expect(mobileKernel.resolveSlots("chat_header_action").map((s) => s.pluginId)).toEqual(["threads", "browser"]);

    expect(mobileKernel.disablePlugin("health")).toBe(true);
    expect(mobileKernel.getVersion()).toBe(v0 + 1);
    expect(listener).toHaveBeenCalledTimes(1);
    expect(mobileKernel.resolveSlots("settings_panel").map((s) => s.pluginId)).toEqual(["settings", "focus"]);

    expect(mobileKernel.enablePlugin("health")).toBe(true);
    expect(mobileKernel.getVersion()).toBe(v0 + 2);
    expect(listener).toHaveBeenCalledTimes(2);
    expect(mobileKernel.resolveSlots("settings_panel").map((s) => s.pluginId)).toEqual(["settings", "health", "focus"]);

    unsub();
    mobileKernel.disablePlugin("focus");
    expect(listener).toHaveBeenCalledTimes(2);
  });

  it("maps network link kinds and forwards deduplicated store transitions through attachMobileLifecycleObservers", async () => {
    expect(toClientNetworkLink(false, "wifi")).toBe("offline");
    expect(toClientNetworkLink(true, "none")).toBe("offline");
    expect(toClientNetworkLink(true, "wifi")).toBe("wifi");
    expect(toClientNetworkLink(true, "cellular")).toBe("cellular");
    expect(toClientNetworkLink(true, "ethernet")).toBe("ethernet");
    expect(toClientNetworkLink(true, "vpn")).toBe("unknown");
    expect(toClientNetworkLink(true, undefined)).toBe("unknown");

    const sessionStore = createStore<SessionState>()(() => ({ status: "starting", serverUrl: null, fallback: null }) as SessionState);
    const fallbackStore = createStore<FallbackState>()(() => ({ using: "server" }) as FallbackState);
    const connectionStore = createConnectionStore();
    const roomSyncStore = createRoomSyncStore();
    let linkKind: NetworkLinkKind = "wifi";

    const dispatched: ClientLifecycleEvent[] = [];
    const detach = attachMobileLifecycleObservers({
      sessionStore,
      fallbackStore,
      connectionStore,
      roomSyncStore,
      getActiveServerId: (session, using) => {
        if (using === "fallback") return session.fallback?.signedIn ? `fb:${session.fallback.url}` : null;
        return session.status === "signedIn" ? session.serverUrl : null;
      },
      getNetworkKind: () => linkKind,
      dispatch: async (event) => {
        dispatched.push(event);
        return { ok: [], failed: [] };
      },
    });

    sessionStore.setState({ status: "signedIn", serverUrl: "srv-1", fallback: { url: "srv-fb", signedIn: true, machineId: null } });
    sessionStore.setState({ serverUrl: "srv-2" });
    fallbackStore.setState({ using: "fallback" });
    sessionStore.setState({ status: "signedOut", serverUrl: null });

    // Interface handoff without osOnline flip triggers via roomSyncStore.bumpReconnectAll.
    linkKind = "cellular";
    roomSyncStore.getState().bumpReconnectAll();
    // Same online + link must be deduplicated.
    roomSyncStore.getState().bumpReconnectAll();

    // Offline and back online via connectionStore.
    connectionStore.getState().setOsOnline(false);
    connectionStore.getState().setOsOnline(false);
    linkKind = "wifi";
    connectionStore.getState().setOsOnline(true);

    await Promise.resolve();

    expect(dispatched).toEqual([
      { type: "server_change", previousServerId: null, serverId: "srv-1" },
      { type: "server_change", previousServerId: "srv-1", serverId: "srv-2" },
      { type: "server_change", previousServerId: "srv-2", serverId: "fb:srv-fb" },
      { type: "sign_out", previousServerId: "fb:srv-fb" },
      { type: "network_change", online: true, link: "cellular" },
      { type: "network_change", online: false, link: "offline" },
      { type: "network_change", online: true, link: "wifi" },
    ]);

    detach();
    dispatched.length = 0;
    linkKind = "ethernet";
    roomSyncStore.getState().bumpReconnectAll();
    sessionStore.setState({ status: "signedIn", serverUrl: "srv-3" });
    await Promise.resolve();
    expect(dispatched).toEqual([]);
  });

  it("adapts OpenSecondHttp onto HostHttpClient forwarding query, signal, and timeoutMs", async () => {
    const controller = new AbortController();
    const http = {
      get: vi.fn(async () => ({ ok: true, method: "GET" })),
      post: vi.fn(async () => ({ ok: true, method: "POST" })),
      put: vi.fn(async () => ({ ok: true, method: "PUT" })),
      patch: vi.fn(async () => ({ ok: true, method: "PATCH" })),
      delete: vi.fn(async () => ({ ok: true, method: "DELETE" })),
    } as unknown as OpenSecondHttp;

    const hostHttp = createMobileHostHttp(http);
    const opts = { query: { room: 7, active: true, skip: undefined }, signal: controller.signal, timeoutMs: 4200 };

    await hostHttp.get("/api/plugins/focus/state", opts);
    await hostHttp.post("/api/plugins/focus/frames", { action: "pin" }, opts);
    await hostHttp.put("/api/plugins/focus/config", { enabled: true }, opts);
    await hostHttp.patch("/api/plugins/focus/item", { title: "Updated" }, opts);
    await hostHttp.delete("/api/plugins/focus/item", opts);

    expect(http.get).toHaveBeenCalledWith(
      "/api/plugins/focus/state",
      { room: 7, active: true, skip: undefined },
      { signal: controller.signal, timeoutMs: 4200 },
    );
    expect(http.post).toHaveBeenCalledWith("/api/plugins/focus/frames", { action: "pin" }, opts);
    expect(http.put).toHaveBeenCalledWith("/api/plugins/focus/config", { enabled: true }, opts);
    expect(http.patch).toHaveBeenCalledWith("/api/plugins/focus/item", { title: "Updated" }, opts);
    expect(http.delete).toHaveBeenCalledWith("/api/plugins/focus/item", opts);

    await hostHttp.get("/api/plugins/health/summary");
    expect(http.get).toHaveBeenLastCalledWith("/api/plugins/health/summary", undefined, {});

    const kernel = createMobileKernel({ plugins: [] });
    bindMobileServices(kernel, { http });
    expect(kernel.hasService(HOST_HTTP_TOKEN)).toBe(true);
    await kernel.requireService(HOST_HTTP_TOKEN).get("/api/from-http");
    expect(http.get).toHaveBeenLastCalledWith("/api/from-http", undefined, {});

    const apiKernel = createMobileKernel({ plugins: [] });
    bindMobileServices(apiKernel, { api: { http } as OpenSecondApi });
    expect(apiKernel.hasService(HOST_HTTP_TOKEN)).toBe(true);
    await apiKernel.requireService(HOST_HTTP_TOKEN).get("/api/from-api-http");
    expect(http.get).toHaveBeenLastCalledWith("/api/from-api-http", undefined, {});

    const customHostHttp = createMobileHostHttp(http);
    bindMobileServices(apiKernel, { hostHttp: customHostHttp, http });
    expect(apiKernel.requireService(HOST_HTTP_TOKEN)).toBe(customHostHttp);
  });

  it("binds default namespaced HOST_STORAGE_TOKEN and optional HOST_NAVIGATION_TOKEN", () => {
    let alphaKeyValue: string | undefined;
    let betaKeyValue: string | undefined;

    const kernel = createMobileKernel({
      plugins: [
        {
          manifest: {
            id: "alpha-storage",
            name: "Alpha Storage",
            version: "0.1.0",
            description: "Alpha storage test plugin",
            platforms: ["mobile"],
            capabilities: ["storage"],
          },
          setup(ctx) {
            ctx.getStorage()?.set("shared-key", "alpha");
            alphaKeyValue = ctx.getStorage()?.get<string>("shared-key");
          },
        },
        {
          manifest: {
            id: "beta-storage",
            name: "Beta Storage",
            version: "0.1.0",
            description: "Beta storage test plugin",
            platforms: ["mobile"],
            capabilities: ["storage"],
          },
          setup(ctx) {
            ctx.getStorage()?.set("shared-key", "beta");
            betaKeyValue = ctx.getStorage()?.get<string>("shared-key");
          },
        },
      ],
    });

    expect(kernel.hasService(HOST_STORAGE_TOKEN)).toBe(true);
    expect(kernel.hasService(HOST_NAVIGATION_TOKEN)).toBe(false);
    expect(alphaKeyValue).toBe("alpha");
    expect(betaKeyValue).toBe("beta");
    expect(kernel.requireService(HOST_STORAGE_TOKEN).keys()).toEqual(["ext:alpha-storage:shared-key", "ext:beta-storage:shared-key"]);

    const customStorage = createMemoryHostStorage();
    const navigation: HostNavigation = { openRoute: vi.fn(), openSettings: vi.fn(), goBack: vi.fn() };
    bindMobileServices(kernel, { hostStorage: customStorage, hostNavigation: navigation });
    expect(kernel.requireService(HOST_STORAGE_TOKEN)).toBe(customStorage);
    expect(kernel.requireService(HOST_NAVIGATION_TOKEN)).toBe(navigation);
  });

  it("logs event subscriber failures via onEventError without aborting sibling subscribers", () => {
    const boom = new Error("event boom");
    const sibling = vi.fn();
    const kernel = createMobileKernel({
      plugins: [
        {
          manifest: {
            id: "failing-events",
            name: "Failing Events",
            version: "0.1.0",
            description: "Throws on live event",
            platforms: ["mobile"],
            capabilities: ["events"],
          },
          setup(ctx) {
            ctx.addDisposable(
              ctx.onEvent("focus.updated", () => {
                throw boom;
              }),
            );
          },
        },
        {
          manifest: {
            id: "healthy-events",
            name: "Healthy Events",
            version: "0.1.0",
            description: "Receives live event",
            platforms: ["mobile"],
            capabilities: ["events"],
          },
          setup(ctx) {
            ctx.addDisposable(ctx.onEvent("focus.updated", sibling));
          },
        },
      ],
    });

    const delivered = kernel.emitEvent({ topic: "focus.updated", pluginId: "focus", payload: { roomId: 3 } });
    expect(delivered).toBe(2);
    expect(sibling).toHaveBeenCalledTimes(1);
    expect(logged).toEqual([{ where: "plugin:failing-events:event:focus.updated", cause: boom }]);
  });

  it("registers Focus and Health Host SDK routes, slots, and contributions", () => {
    const focusRoute = mobileKernel.resolveRoute(FOCUS_ROUTE_ID);
    expect(focusRoute?.pluginId).toBe("focus");
    expect(focusRoute?.declaration).toEqual({ routeId: "Focus", title: "Focus", presentation: "screen" });

    const focusContrib = mobileKernel.resolveContributions(FOCUS_WORK_STRIP_CONTRIBUTION_POINT);
    expect(focusContrib).toHaveLength(1);
    expect(focusContrib[0]?.pluginId).toBe("focus");

    const settingsSlots = mobileKernel.resolveSlots("settings_panel");
    expect(settingsSlots.map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "settings:settings-main:100",
      "health:health-settings-row:60",
      "focus:focus-settings-row:50",
    ]);
  });

  it("satisfies the Delete-One-Extension invariant when focus and health are omitted or unregistered", async () => {
    const events: ClientLifecycleEvent[] = [
      { type: "boot", serverId: "srv-a" },
      { type: "foreground" },
      { type: "background" },
      { type: "network_change", online: true, link: "wifi" },
      { type: "server_change", previousServerId: "srv-a", serverId: "srv-b" },
      { type: "sign_out", previousServerId: "srv-b" },
    ];

    const stripped = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== "focus" && p.manifest.id !== "health"),
    });
    expect(stripped.listPlugins()).toHaveLength(10);
    expect(stripped.resolveSlots("settings_panel").map((s) => s.pluginId)).toEqual(["settings"]);
    expect(stripped.resolveRoute(FOCUS_ROUTE_ID)).toBeUndefined();
    expect(stripped.resolveContributions(FOCUS_WORK_STRIP_CONTRIBUTION_POINT)).toEqual([]);
    for (const event of events) {
      const result = await stripped.dispatchLifecycle(event);
      expect(result.failed).toEqual([]);
    }

    const runtime = createMobileKernel();
    expect(runtime.unregisterPlugin("focus")).toBe(true);
    expect(runtime.unregisterPlugin("health")).toBe(true);
    expect(runtime.listPlugins()).toHaveLength(10);
    expect(runtime.resolveSlots("settings_panel").map((s) => s.pluginId)).toEqual(["settings"]);
    expect(runtime.resolveRoute(FOCUS_ROUTE_ID)).toBeUndefined();
    expect(runtime.resolveContributions(FOCUS_WORK_STRIP_CONTRIBUTION_POINT)).toEqual([]);
    for (const event of events) {
      const result = await runtime.dispatchLifecycle(event);
      expect(result.failed).toEqual([]);
    }
  });

  it("registers Diary, Ops, Cloud VM, and Browser Host SDK routes, slots, dependencies, and capabilities", () => {
    expect(mobileKernel.resolveRoute(DIARY_ROUTE_ID)?.pluginId).toBe("diary");
    expect(mobileKernel.resolveRoute(DIARY_ROUTE_ID)?.declaration).toEqual({
      routeId: "Diary",
      title: "Diary",
      presentation: "screen",
    });
    expect(mobileKernel.resolveRoute(QUICK_NOTE_ROUTE_ID)?.pluginId).toBe("diary");
    expect(mobileKernel.resolveRoute(QUICK_NOTE_ROUTE_ID)?.declaration).toEqual({
      routeId: "QuickNote",
      title: "Quick note",
      presentation: "modal",
    });
    expect(mobileKernel.resolveRoute(LIVE_SCREEN_ROUTE_ID)?.pluginId).toBe("cloud-vm");
    expect(mobileKernel.resolveRoute(LIVE_SCREEN_ROUTE_ID)?.declaration).toEqual({
      routeId: "LiveScreen",
      title: "Live screen",
      presentation: "screen",
    });
    expect(mobileKernel.resolveRoute(BROWSER_ROUTE_ID)?.pluginId).toBe("browser");
    expect(mobileKernel.resolveRoute(BROWSER_ROUTE_ID)?.declaration).toEqual({
      routeId: "Browser",
      title: "OpenSecond's browser",
      presentation: "screen",
    });

    expect(
      mobileKernel.resolveSlots("sidebar_section").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`),
    ).toEqual(["rooms:rooms-list:100", "agents:agents-roster:85", "diary:diary-notes:70"]);
    expect(
      mobileKernel.resolveSlots("chat_message_action").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`),
    ).toEqual(["ops:ops-report-action:80"]);
    expect(mobileKernel.resolveSlots("right_rail").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "cloud-vm:cloud-vm-live-screen:70",
    ]);
    expect(
      mobileKernel.resolveSlots("chat_header_action").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`),
    ).toEqual(["threads:threads-header:90", "browser:browser-live-view:80"]);

    const records = new Map(mobileKernel.listPlugins().map((r) => [r.manifest.id, r.manifest]));
    expect(records.get("diary")?.dependsOn).toEqual(["settings"]);
    expect(records.get("diary")?.capabilities).toEqual(
      expect.arrayContaining(["ui_slots", "lifecycle", "services", "events", "routes", "storage"]),
    );
    expect(records.get("ops")?.dependsOn).toEqual(["chat"]);
    expect(records.get("ops")?.capabilities).toEqual(expect.arrayContaining(["ui_slots", "lifecycle", "services", "events"]));
    expect(records.get("cloud-vm")?.dependsOn).toEqual(["settings"]);
    expect(records.get("cloud-vm")?.capabilities).toEqual(
      expect.arrayContaining(["ui_slots", "lifecycle", "services", "events", "routes"]),
    );
    expect(records.get("browser")?.dependsOn).toEqual(["chat"]);
    expect(records.get("browser")?.capabilities).toEqual(expect.arrayContaining(["ui_slots", "lifecycle", "services", "events", "routes"]));
  });

  it("satisfies the Delete-One-Extension invariant for diary, ops, cloud-vm, and browser individually and together", async () => {
    const events: ClientLifecycleEvent[] = [
      { type: "boot", serverId: "srv-a" },
      { type: "foreground" },
      { type: "background" },
      { type: "network_change", online: true, link: "wifi" },
      { type: "server_change", previousServerId: "srv-a", serverId: "srv-b" },
      { type: "sign_out", previousServerId: "srv-b" },
    ];

    const targets = [
      { id: "diary", slot: "sidebar_section", remainingSlotPlugins: ["rooms", "agents"], routes: [DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID] },
      { id: "ops", slot: "chat_message_action", remainingSlotPlugins: [], routes: [] },
      { id: "cloud-vm", slot: "right_rail", remainingSlotPlugins: [], routes: [LIVE_SCREEN_ROUTE_ID] },
      { id: "browser", slot: "chat_header_action", remainingSlotPlugins: ["threads"], routes: [BROWSER_ROUTE_ID] },
    ] as const;

    const allRoutes = [DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID, LIVE_SCREEN_ROUTE_ID, BROWSER_ROUTE_ID] as const;

    for (const target of targets) {
      const omitted = createMobileKernel({
        plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== target.id),
      });
      const runtime = createMobileKernel();
      expect(runtime.unregisterPlugin(target.id)).toBe(true);

      for (const kernel of [omitted, runtime]) {
        expect(kernel.listPlugins()).toHaveLength(11);
        expect(kernel.resolveSlots(target.slot).map((s) => s.pluginId)).toEqual([...target.remainingSlotPlugins]);
        for (const routeId of allRoutes) {
          if ((target.routes as readonly string[]).includes(routeId)) {
            expect(kernel.resolveRoute(routeId)).toBeUndefined();
          } else {
            expect(kernel.resolveRoute(routeId)).toBeDefined();
          }
        }
        expect(kernel.emitEvent({ topic: `${target.id}.updated`, pluginId: target.id })).toBe(0);
        for (const event of events) {
          const result = await kernel.dispatchLifecycle(event);
          expect(result.failed).toEqual([]);
        }
      }
    }

    const removedIds = new Set<string>(targets.map((t) => t.id));
    const omittedAll = createMobileKernel({
      plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => !removedIds.has(p.manifest.id)),
    });
    const runtimeAll = createMobileKernel();
    for (const target of targets) {
      expect(runtimeAll.unregisterPlugin(target.id)).toBe(true);
    }

    for (const kernel of [omittedAll, runtimeAll]) {
      expect(kernel.listPlugins()).toHaveLength(8);
      for (const target of targets) {
        expect(kernel.resolveSlots(target.slot).map((s) => s.pluginId)).toEqual([...target.remainingSlotPlugins]);
        expect(kernel.emitEvent({ topic: `${target.id}.updated`, pluginId: target.id })).toBe(0);
      }
      for (const routeId of allRoutes) {
        expect(kernel.resolveRoute(routeId)).toBeUndefined();
      }
      for (const event of events) {
        const result = await kernel.dispatchLifecycle(event);
        expect(result.failed).toEqual([]);
      }
    }
  });
});
