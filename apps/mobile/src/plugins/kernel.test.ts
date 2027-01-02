import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  ManifestValidationError,
  createMemoryHostStorage,
  validateClientManifest,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientPluginManifest,
  type HostHttpClient,
  type HostNavigation,
  type HostUiBridge,
} from "@opensecond/client-kernel";
import type { AlertButton, AlertOptions } from "react-native";
import { AGENTS_MOBILE_ROUTE_IDS } from "@opensecond/ext-agents/manifest";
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
import { navDrawerGroups } from "@/navigation/navDrawer";
import type { PushState } from "@/push/registration";
import { createConnectionStore } from "@/state/connection";
import type { FallbackState } from "@/state/fallback";
import type { PrefsState } from "@/state/prefs";
import { createRoomSyncStore } from "@/state/roomSync";
import type { SessionState } from "@/state/session";
import type { ThemeState } from "@/state/theme";
import type { SyncEngine } from "@/sync";
import { createMobileHostUi, type MobileAlertFn } from "./hostUi";
import {
  BUILT_IN_MOBILE_PLUGINS,
  attachMobileLifecycleObservers,
  bindMobileServices,
  createMobileHostHttp,
  createMobileKernel,
  dispatchMobileLifecycle,
  initMobileKernel,
  mobileKernel,
  normalizeServerPluginsForMobile,
  resetMobileKernelForTests,
  resolveMobileKernelMessageBlockRenderer,
  syncMobileServerPlugins,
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
  "tasks",
  "diary",
  "health",
  "focus",
  "ops",
  "cloud-vm",
  "browser",
  "jobq",
  "agents",
  "briefings",
  "calendar",
  "compact",
  "jisr",
  "dark",
  "memory",
  "onboarding",
  "perceive",
  "routines",
  "theme",
  "wake",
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

const rnMocks = vi.hoisted(() => ({
  alert: vi.fn<(title: string, message?: string, buttons?: AlertButton[], options?: AlertOptions) => void>(),
  openURL: vi.fn<(url: string) => Promise<void>>(async () => undefined),
}));

vi.mock("react-native", () => ({
  Alert: { alert: rnMocks.alert },
  Linking: { openURL: rnMocks.openURL },
}));

const clipboardMocks = vi.hoisted(() => ({
  setStringAsync: vi.fn<(text: string) => Promise<boolean>>(async () => true),
}));

vi.mock("expo-clipboard", () => ({
  setStringAsync: clipboardMocks.setStringAsync,
}));

let prevLogSink: LogSink | null = null;
const logged: { where: string; cause: unknown }[] = [];

beforeEach(() => {
  logged.length = 0;
  rnMocks.alert.mockReset();
  rnMocks.openURL.mockReset().mockResolvedValue(undefined);
  clipboardMocks.setStringAsync.mockReset().mockResolvedValue(true);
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
  it("registers all 13 built-in plugins plus 11 lazy declarative extensions with valid unique mobile manifests", () => {
    expect(BUILT_IN_MOBILE_PLUGINS).toHaveLength(13);
    const records = mobileKernel.listPlugins();
    expect(records.map((r) => r.manifest.id)).toEqual([...EXPECTED_PLUGIN_IDS]);

    const seenIds = new Set<string>();
    for (const record of records) {
      expect(() => validateClientManifest(record.manifest)).not.toThrow();
      expect(seenIds.has(record.manifest.id)).toBe(false);
      seenIds.add(record.manifest.id);
      expect(record.manifest.platforms).toContain("mobile");
      if (record.manifest.id === "agents" || record.manifest.id === "jobq") {
        expect(record.manifest.serverManaged).toBe(true);
        expect(record.manifest.defaultEnabled).toBe(false);
        expect(record.enabled).toBe(false);
      } else {
        expect(record.enabled).toBe(true);
      }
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
    expect(mobileKernel.resolveSlots("sidebar_section").map((s) => s.pluginId)).toEqual(["rooms", "diary"]);
    expect(mobileKernel.resolveSlots("chat_header_action").map((s) => s.pluginId)).toEqual(["threads", "browser", "tasks"]);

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
    expect(stripped.listPlugins()).toHaveLength(11);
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
    expect(runtime.listPlugins()).toHaveLength(22);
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
    ).toEqual(["rooms:rooms-list:100", "diary:diary-notes:70"]);
    expect(
      mobileKernel.resolveSlots("chat_message_action").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`),
    ).toEqual(["ops:ops-report-action:80", "tasks:tasks-chat-message-action:70"]);
    expect(mobileKernel.resolveSlots("right_rail").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`)).toEqual([
      "cloud-vm:cloud-vm-live-screen:70",
    ]);
    expect(
      mobileKernel.resolveSlots("chat_header_action").map((s) => `${s.pluginId}:${s.declaration.slotId}:${s.declaration.priority}`),
    ).toEqual(["threads:threads-header:90", "browser:browser-live-view:80", "tasks:tasks-chat-header-action:70"]);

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
      { id: "diary", slot: "sidebar_section", remainingSlotPlugins: ["rooms"], routes: [DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID] },
      { id: "ops", slot: "chat_message_action", remainingSlotPlugins: ["tasks"], routes: [] },
      { id: "cloud-vm", slot: "right_rail", remainingSlotPlugins: [], routes: [LIVE_SCREEN_ROUTE_ID] },
      { id: "browser", slot: "chat_header_action", remainingSlotPlugins: ["threads", "tasks"], routes: [BROWSER_ROUTE_ID] },
    ] as const;

    const allRoutes = [DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID, LIVE_SCREEN_ROUTE_ID, BROWSER_ROUTE_ID] as const;

    for (const target of targets) {
      const omitted = createMobileKernel({
        plugins: BUILT_IN_MOBILE_PLUGINS.filter((p) => p.manifest.id !== target.id),
      });
      const runtime = createMobileKernel();
      expect(runtime.unregisterPlugin(target.id)).toBe(true);

      for (const kernel of [omitted, runtime]) {
        expect(kernel.listPlugins()).toHaveLength(kernel === omitted ? 12 : 23);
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
      expect(kernel.listPlugins()).toHaveLength(kernel === omittedAll ? 9 : 20);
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

  it("binds default HOST_UI_TOKEN and honors custom hostUi overrides without clobbering existing bindings", () => {
    expect(mobileKernel.hasService(HOST_UI_TOKEN)).toBe(true);
    const defaultUi = mobileKernel.requireService(HOST_UI_TOKEN);
    expect(typeof defaultUi.confirm).toBe("function");
    expect(typeof defaultUi.notify).toBe("function");
    expect(typeof defaultUi.copyText).toBe("function");
    expect(typeof defaultUi.openExternal).toBe("function");

    const customUi: HostUiBridge = {
      confirm: vi.fn(async () => true),
      notify: vi.fn(),
      copyText: vi.fn(async () => true),
      openExternal: vi.fn(async () => true),
    };

    const injected = createMobileKernel({ plugins: [], services: { hostUi: customUi } });
    expect(injected.requireService(HOST_UI_TOKEN)).toBe(customUi);

    bindMobileServices(injected, {});
    expect(injected.requireService(HOST_UI_TOKEN)).toBe(customUi);

    const bound = createMobileKernel({ plugins: [] });
    expect(bound.hasService(HOST_UI_TOKEN)).toBe(true);
    bindMobileServices(bound, { hostUi: customUi });
    expect(bound.requireService(HOST_UI_TOKEN)).toBe(customUi);
  });

  it("resolves confirm buttons once across confirm, cancel, dismiss, non-function, and throwing alert handlers", async () => {
    const alert = vi.fn<MobileAlertFn>();
    const ui = createMobileHostUi({ alert });

    const confirmed = ui.confirm({ title: "Delete item?", message: "This cannot be undone.", destructive: true });
    expect(alert).toHaveBeenCalledTimes(1);
    const [title, message, buttons, options] = alert.mock.calls[0]!;
    expect(title).toBe("Delete item?");
    expect(message).toBe("This cannot be undone.");
    expect(buttons?.[0]).toMatchObject({ text: "Cancel", style: "cancel" });
    expect(buttons?.[1]).toMatchObject({ text: "Confirm", style: "destructive" });
    expect(options?.cancelable).toBe(true);
    buttons?.[1]?.onPress?.();
    buttons?.[0]?.onPress?.();
    options?.onDismiss?.();
    await expect(confirmed).resolves.toBe(true);

    alert.mockClear();
    const cancelled = ui.confirm({ title: "Discard draft?", cancelLabel: "Keep", confirmLabel: "Discard" });
    const [, , customButtons] = alert.mock.calls[0]!;
    expect(customButtons?.[0]).toMatchObject({ text: "Keep", style: "cancel" });
    expect(customButtons?.[1]).toMatchObject({ text: "Discard", style: "default" });
    customButtons?.[0]?.onPress?.();
    customButtons?.[1]?.onPress?.();
    await expect(cancelled).resolves.toBe(false);

    alert.mockClear();
    const dismissed = ui.confirm({ title: "Proceed?" });
    const [, , , dismissOptions] = alert.mock.calls[0]!;
    dismissOptions?.onDismiss?.();
    await expect(dismissed).resolves.toBe(false);

    const nonFnUi = createMobileHostUi({ alert: "not-a-fn" as unknown as MobileAlertFn });
    await expect(nonFnUi.confirm({ title: "Nope" })).resolves.toBe(false);

    const throwingUi = createMobileHostUi({
      alert: () => {
        throw new Error("alert boom");
      },
    });
    await expect(throwingUi.confirm({ title: "Boom" })).resolves.toBe(false);

    const defaultUi = createMobileHostUi();
    const defaultConfirm = defaultUi.confirm({ title: "Default alert?" });
    await vi.waitFor(() => {
      expect(rnMocks.alert).toHaveBeenCalledTimes(1);
    });
    rnMocks.alert.mock.calls[0]?.[2]?.[1]?.onPress?.();
    await expect(defaultConfirm).resolves.toBe(true);
  });

  it("handles notify, copyText, and openExternal overrides, defaults, and error fallbacks", async () => {
    const notify = vi.fn();
    const alert = vi.fn<MobileAlertFn>();
    const copyText = vi.fn(async () => true);
    const openExternal = vi.fn(async () => true);

    const overrideUi = createMobileHostUi({ notify, alert, copyText, openExternal });
    overrideUi.notify({ title: "Synced", body: "3 rooms updated", tone: "success" });
    expect(notify).toHaveBeenCalledWith({ title: "Synced", body: "3 rooms updated", tone: "success" });
    expect(alert).not.toHaveBeenCalled();
    await expect(overrideUi.copyText("hello")).resolves.toBe(true);
    expect(copyText).toHaveBeenCalledWith("hello");
    await expect(overrideUi.openExternal("https://example.com")).resolves.toBe(true);
    expect(openExternal).toHaveBeenCalledWith("https://example.com");

    const alertFallbackUi = createMobileHostUi({ alert });
    alertFallbackUi.notify({ title: "Notice", body: "Body text" });
    expect(alert).toHaveBeenCalledWith("Notice", "Body text");

    const failingOverrideUi = createMobileHostUi({
      copyText: async () => {
        throw new Error("copy fail");
      },
      openExternal: async () => {
        throw new Error("open fail");
      },
    });
    await expect(failingOverrideUi.copyText("x")).resolves.toBe(false);
    await expect(failingOverrideUi.openExternal("https://bad.example")).resolves.toBe(false);

    const defaultUi = createMobileHostUi();
    defaultUi.notify({ title: "Default notice", body: "From Alert" });
    await vi.waitFor(() => {
      expect(rnMocks.alert).toHaveBeenCalledWith("Default notice", "From Alert");
    });

    await expect(defaultUi.copyText("clip-me")).resolves.toBe(true);
    expect(clipboardMocks.setStringAsync).toHaveBeenCalledWith("clip-me");
    clipboardMocks.setStringAsync.mockResolvedValueOnce(false);
    await expect(defaultUi.copyText("clip-false")).resolves.toBe(false);
    clipboardMocks.setStringAsync.mockRejectedValueOnce(new Error("clipboard unavailable"));
    await expect(defaultUi.copyText("clip-err")).resolves.toBe(false);

    await expect(defaultUi.openExternal("https://opensecond.ai")).resolves.toBe(true);
    expect(rnMocks.openURL).toHaveBeenCalledWith("https://opensecond.ai");
    rnMocks.openURL.mockRejectedValueOnce(new Error("cannot open url"));
    await expect(defaultUi.openExternal("bad://url")).resolves.toBe(false);
  });

  it("auto-syncs drop-in runtime extensions with default lazy slot loaders and clears them on sign_out", async () => {
    const { clearMobileRuntimeExtensions, syncMobileRuntimeExtensions } = await import("./declarativeExtensions");
    const http: HostHttpClient = {
      get: <T>(path: string): Promise<T> => {
        if (path === "/api/plugins/runtime") {
          return Promise.resolve({
            directory: "/tmp/ext",
            extensions: [
              {
                id: "mobile-dropin",
                name: "Mobile Drop-In",
                version: "1.0.0",
                description: "Runtime extension",
                source: "runtime",
                enabled: true,
                capabilities: ["ui_slots"],
                uiSlots: [
                  {
                    slot: "sidebar_section",
                    slotId: "mobile-dropin-section",
                    title: "Mobile Drop-In",
                    priority: 15,
                  },
                ],
                hasView: true,
                healthStatus: "healthy",
              },
            ],
          } as T);
        }
        if (path === "/api/plugins/runtime/mobile-dropin/view") {
          return Promise.resolve({
            id: "mobile-dropin",
            title: "Mobile Drop-In",
            nodes: [{ kind: "notice", tone: "neutral", title: "Mobile Live" }],
          } as T);
        }
        return Promise.reject(new Error(`unexpected path: ${path}`));
      },
      post: () => Promise.reject(new Error("unexpected post")),
      put: () => Promise.reject(new Error("unexpected put")),
      patch: () => Promise.reject(new Error("unexpected patch")),
      delete: () => Promise.reject(new Error("unexpected delete")),
    };

    const kernel = createMobileKernel({ plugins: [], services: { hostHttp: http } });
    const sessionStore = createStore<SessionState>()(() => ({ status: "signedOut", serverUrl: null, fallback: null }) as SessionState);
    const fallbackStore = createStore<FallbackState>()(() => ({ using: "server" }) as FallbackState);
    const connectionStore = createConnectionStore();
    const roomSyncStore = createRoomSyncStore();

    const detach = attachMobileLifecycleObservers({
      kernel,
      sessionStore,
      fallbackStore,
      connectionStore,
      roomSyncStore,
      getActiveServerId: (session) => (session.status === "signedIn" ? session.serverUrl : null),
      getNetworkKind: () => "wifi",
      dispatch: async () => ({ ok: [], failed: [] }),
    });

    try {
      sessionStore.setState({ status: "signedIn", serverUrl: "https://example.test", fallback: null });
      await vi.waitFor(() => {
        expect(kernel.resolveSlots("sidebar_section").map((s) => s.pluginId)).toEqual(["mobile-dropin"]);
      });

      const slotEntry = kernel.resolveSlots("sidebar_section")[0]!;
      expect(slotEntry.declaration.slotId).toBe("mobile-dropin-section");
      expect(typeof slotEntry.loader).toBe("function");

      sessionStore.setState({ status: "signedOut", serverUrl: null, fallback: null });
      expect(kernel.resolveSlots("sidebar_section")).toEqual([]);

      const manual = await syncMobileRuntimeExtensions(kernel, http);
      expect(manual.registered).toEqual(["mobile-dropin"]);
      expect(clearMobileRuntimeExtensions(kernel)).toEqual(["mobile-dropin"]);
      expect(kernel.resolveSlots("sidebar_section")).toEqual([]);
    } finally {
      detach();
    }
  });

  it("prevents stale server-A runtime responses from overwriting server-B and clears extensions when server-B fails", async () => {
    let callCount = 0;
    let resolveServerA!: (value: unknown) => void;
    const serverAPromise = new Promise((resolve) => {
      resolveServerA = resolve;
    });

    const http: HostHttpClient = {
      get: <T>(path: string): Promise<T> => {
        if (path !== "/api/plugins/runtime") return Promise.reject(new Error(`unexpected path: ${path}`));
        callCount += 1;
        if (callCount === 1) return serverAPromise as Promise<T>;
        if (callCount === 2) {
          return Promise.resolve({
            directory: "/srv-b/ext",
            extensions: [
              {
                id: "srv-b-ext",
                name: "Server B",
                version: "1.0.0",
                description: "B",
                source: "runtime",
                enabled: true,
                capabilities: ["ui_slots"],
                uiSlots: [{ slot: "sidebar_section", slotId: "b-slot", title: "B", priority: 10 }],
                hasView: false,
                healthStatus: "healthy",
              },
            ],
          } as T);
        }
        return Promise.reject(new Error("404 not found"));
      },
      post: () => Promise.reject(new Error("unexpected post")),
      put: () => Promise.reject(new Error("unexpected put")),
      patch: () => Promise.reject(new Error("unexpected patch")),
      delete: () => Promise.reject(new Error("unexpected delete")),
    };

    const kernel = createMobileKernel({ plugins: [], services: { hostHttp: http } });
    const sessionStore = createStore<SessionState>()(() => ({ status: "signedOut", serverUrl: null, fallback: null }) as SessionState);
    const fallbackStore = createStore<FallbackState>()(() => ({ using: "server" }) as FallbackState);
    const connectionStore = createConnectionStore();
    const roomSyncStore = createRoomSyncStore();

    const detach = attachMobileLifecycleObservers({
      kernel,
      sessionStore,
      fallbackStore,
      connectionStore,
      roomSyncStore,
      getActiveServerId: (session) => (session.status === "signedIn" ? session.serverUrl : null),
      getNetworkKind: () => "wifi",
      dispatch: async () => ({ ok: [], failed: [] }),
    });

    try {
      // Connect to Server A (slow), then immediately switch to Server B (fast).
      sessionStore.setState({ status: "signedIn", serverUrl: "https://server-a.test", fallback: null });
      sessionStore.setState({ status: "signedIn", serverUrl: "https://server-b.test", fallback: null });
      await vi.waitFor(() => {
        expect(kernel.resolveSlots("sidebar_section").map((s) => s.pluginId)).toEqual(["srv-b-ext"]);
      });

      // Late Server A response resolves after Server B; Server B's extension must stay intact.
      resolveServerA({
        directory: "/srv-a/ext",
        extensions: [
          {
            id: "srv-a-ext",
            name: "Server A",
            version: "1.0.0",
            description: "A",
            source: "runtime",
            enabled: true,
            capabilities: ["ui_slots"],
            uiSlots: [{ slot: "sidebar_section", slotId: "a-slot", title: "A", priority: 10 }],
            hasView: false,
            healthStatus: "healthy",
          },
        ],
      });
      await Promise.resolve();
      await Promise.resolve();
      expect(kernel.resolveSlots("sidebar_section").map((s) => s.pluginId)).toEqual(["srv-b-ext"]);

      // Switching to Server C (404 / no runtime endpoint) must clear Server B's extensions immediately.
      sessionStore.setState({ status: "signedIn", serverUrl: "https://server-c.test", fallback: null });
      expect(kernel.resolveSlots("sidebar_section")).toEqual([]);
    } finally {
      detach();
    }
  });

  it("exposes HOST_MESSAGE_BLOCKS_TOKEN on mobileKernel and resolves plugin-registered block renderers", () => {
    const kernel = resetMobileKernelForTests({ plugins: [] });
    const registry = kernel.requireService(HOST_MESSAGE_BLOCKS_TOKEN);
    const renderer = vi.fn((block: unknown) => block);
    const unregister = registry.register("demo.mobile_card", renderer, "demo-plugin");

    expect(resolveMobileKernelMessageBlockRenderer("demo.mobile_card")).toBe(renderer);
    expect(resolveMobileKernelMessageBlockRenderer("unknown.card")).toBeUndefined();

    unregister();
    expect(resolveMobileKernelMessageBlockRenderer("demo.mobile_card")).toBeUndefined();

    registry.register("demo.mobile_owned", renderer, "demo-plugin");
    expect(registry.unregisterByPlugin("demo-plugin")).toBe(1);
    expect(resolveMobileKernelMessageBlockRenderer("demo.mobile_owned")).toBeUndefined();

    resetMobileKernelForTests();
  });

  it("syncs server plugin aliases notes -> diary, hands -> browser, and provisioning -> cloud-vm onto mobileKernel", () => {
    const kernel = createMobileKernel();
    expect(kernel.isPluginEnabled("diary")).toBe(true);
    expect(kernel.isPluginEnabled("browser")).toBe(true);
    expect(kernel.isPluginEnabled("cloud-vm")).toBe(true);

    syncMobileServerPlugins(
      [
        { id: "notes", enabled: false },
        { id: "hands", enabled: false },
        { id: "provisioning", enabled: false },
      ],
      kernel,
    );
    expect(kernel.isPluginEnabled("diary")).toBe(false);
    expect(kernel.isPluginEnabled("browser")).toBe(false);
    expect(kernel.isPluginEnabled("cloud-vm")).toBe(false);

    syncMobileServerPlugins(
      [
        { id: "notes", enabled: true },
        { id: "hands", enabled: true },
        { id: "provisioning", enabled: false },
      ],
      kernel,
    );
    expect(kernel.isPluginEnabled("diary")).toBe(true);
    expect(kernel.isPluginEnabled("browser")).toBe(true);
    expect(kernel.isPluginEnabled("cloud-vm")).toBe(false);

    // Explicit client IDs take precedence over server aliases.
    const normalized = normalizeServerPluginsForMobile([
      { id: "hands", enabled: false },
      { id: "browser", enabled: true },
      { id: "provisioning", enabled: true },
    ]);
    expect(normalized).toEqual([
      { id: "hands", enabled: false },
      { id: "browser", enabled: true },
      { id: "provisioning", enabled: true },
      { id: "cloud-vm", enabled: true },
    ]);
  });

  it("syncs server enablement toggles onto the lazy memory extension", () => {
    const kernel = createMobileKernel();
    expect(kernel.isPluginEnabled("memory")).toBe(true);

    syncMobileServerPlugins([{ id: "memory", enabled: false }], kernel);
    expect(kernel.isPluginEnabled("memory")).toBe(false);

    syncMobileServerPlugins([{ id: "memory", enabled: true }], kernel);
    expect(kernel.isPluginEnabled("memory")).toBe(true);
  });
});

describe("mobile empty-core boundary assertions", () => {
  it("static navDrawerGroups() contains zero vertical items and no Tools group", () => {
    const { groups, footer } = navDrawerGroups();
    expect(groups.map((g) => g.id)).toEqual(["primary"]);
    expect(groups.find((g) => g.id === "tools" || g.title === "Tools")).toBeUndefined();

    const labels = [...groups.flatMap((g) => g.items), footer].map((item) => item.label);
    expect(labels).toEqual(["Home", "Chat", "Channels", "Apps", "Settings"]);
    for (const vertical of ["Diary", "Browser", "Tasks", "Today", "Needs you", "Waiting", "Focus", "Memory", "About you"]) {
      expect(labels).not.toContain(vertical);
    }
  });

  it("keeps extracted vertical feature directories deleted from apps/mobile/src/features/", () => {
    for (const extracted of ["agents", "diary", "browser", "aboutYou", "focus", "cloudVm", "tasks", "issues", "needsYou", "liveWork"]) {
      const featurePath = fileURLToPath(new URL(`../features/${extracted}`, import.meta.url));
      expect(existsSync(featurePath), `apps/mobile/src/features/${extracted} must not exist`).toBe(false);
    }
  });

  it("keeps @opensecond/bot-icons completely removed from apps/mobile/src/", () => {
    const srcRoot = fileURLToPath(new URL("..", import.meta.url));
    const offenders: string[] = [];
    const walk = (dir: string): void => {
      for (const entry of readdirSync(dir, { withFileTypes: true })) {
        const full = join(dir, entry.name);
        if (entry.isDirectory()) {
          walk(full);
        } else if (/\.(ts|tsx|js|jsx|mjs|cjs)$/.test(entry.name)) {
          const text = readFileSync(full, "utf8");
          if (/["']@opensecond\/bot-icons(?:\/[^"']*)?["']/.test(text)) {
            offenders.push(full);
          }
        }
      }
    };
    walk(srcRoot);
    expect(offenders).toEqual([]);
  });

  it("registers agents as optional (defaultEnabled: false) and hides all agents routes, slots, and blocks when disabled", () => {
    const kernel = createMobileKernel();
    expect(kernel.isPluginEnabled("agents")).toBe(false);
    expect(kernel.resolveSlots("settings_panel").map((s) => s.pluginId)).not.toContain("agents");
    for (const routeId of Object.values(AGENTS_MOBILE_ROUTE_IDS)) {
      expect(kernel.resolveRoute(routeId)).toBeUndefined();
    }

    syncMobileServerPlugins([{ id: "agents", enabled: true }], kernel);
    expect(kernel.isPluginEnabled("agents")).toBe(true);
    expect(kernel.resolveSlots("settings_panel").map((s) => s.pluginId)).toContain("agents");
    for (const routeId of Object.values(AGENTS_MOBILE_ROUTE_IDS)) {
      expect(kernel.resolveRoute(routeId)?.pluginId).toBe("agents");
    }

    syncMobileServerPlugins([{ id: "agents", enabled: false }], kernel);
    expect(kernel.isPluginEnabled("agents")).toBe(false);
    expect(kernel.resolveSlots("settings_panel").map((s) => s.pluginId)).not.toContain("agents");
    for (const routeId of Object.values(AGENTS_MOBILE_ROUTE_IDS)) {
      expect(kernel.resolveRoute(routeId)).toBeUndefined();
    }
  });
});
