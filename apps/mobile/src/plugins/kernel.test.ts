import {
  ManifestValidationError,
  validateClientManifest,
  type ClientLifecycleEvent,
  type ClientPlugin,
  type ClientPluginManifest,
} from "@opensecond/client-kernel";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createStore } from "zustand/vanilla";
import type { OpenSecondApi } from "@/api";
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
});
