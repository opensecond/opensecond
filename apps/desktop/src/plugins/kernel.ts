import type { ComponentType } from "react";
import {
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  createClientKernel,
  createMessageBlockRegistry,
  createRuntimeExtensionClient,
  createServiceToken,
  syncRuntimeExtensions,
  type ClientActivationEvent,
  type ClientKernel,
  type ClientLifecycleEvent,
  type ClientLiveEvent,
  type ClientNetworkLinkKind,
  type ClientPlugin,
  type ClientPluginManifest,
  type ClientSlotLoader,
  type DeclarativeViewProvider,
  type HostHttpClient,
  type HostNavigation,
  type HostSettingsTarget,
  type HostStorage,
  type HostUiBridge,
  type LifecycleDispatchResult,
  type MessageBlockRegistry,
  type RuntimeExtensionEntry,
  type ServerPluginDescriptor,
  type SyncRuntimeExtensionsOptions,
  type SyncRuntimeExtensionsResult,
} from "@opensecond/client-kernel";
import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { BRIEFINGS_PLUGIN_ID, createBriefingsDesktopManifest } from "@opensecond/ext-briefings/manifest";
import type { BriefingsExtensionSlotRegistration } from "@opensecond/ext-briefings/plugin";
import { COMPACT_PLUGIN_ID, createCompactManifest } from "@opensecond/ext-compact/manifest";
import { JISR_PLUGIN_ID, createJisrDesktopManifest } from "@opensecond/ext-connectors/manifest";
import type { JisrExtensionSlotRegistration } from "@opensecond/ext-connectors/plugin";
import { DARK_PLUGIN_ID, createDarkDesktopManifest } from "@opensecond/ext-dark/manifest";
import { FOCUS_PLUGIN_ID, createFocusDesktopManifest } from "@opensecond/ext-focus/manifest";
import { createFocusExtension, type FocusExtensionSlotRegistration } from "@opensecond/ext-focus/plugin";
import { HEALTH_PLUGIN_ID, createHealthDesktopManifest } from "@opensecond/ext-health/manifest";
import type { HealthExtensionSlotRegistration } from "@opensecond/ext-health/plugin";
import type { MemoryExtensionSlotRegistration } from "@opensecond/ext-memory/plugin";
import { PERCEIVE_PLUGIN_ID, createPerceiveDesktopManifest } from "@opensecond/ext-perceive/manifest";
import type { PerceiveExtensionSlotRegistration } from "@opensecond/ext-perceive/plugin";
import { ROUTINES_PLUGIN_ID, createRoutinesManifest } from "@opensecond/ext-routines/manifest";
import { THEME_PLUGIN_ID, createThemeDesktopManifest } from "@opensecond/ext-theme/manifest";
import { WAKE_PLUGIN_ID, createWakeDesktopManifest } from "@opensecond/ext-wake/manifest";
import type { WakeExtensionSlotRegistration } from "@opensecond/ext-wake/plugin";
import { createWakeSummaryStore, type WakeSummaryStore } from "@opensecond/ext-wake/store";
import type { StoreApi } from "zustand/vanilla";
import type { PluginDescriptor, PluginLiveEvent } from "@/api/types.ts";
import type { DesktopRoute, SettingsPane } from "@/app/routes.ts";
import { desktopPerf } from "@/state/clientPerf.ts";
import type { ConnectionMode, WorkspaceState } from "@/state/workspaceStore/types.ts";
import { registerAgentsDesktopPlugin } from "./agents/index.ts";
import { desktopBriefingsSummaryStore } from "./briefings/briefingsSummaryCache.ts";
import { BROWSER_PLUGIN_ID, registerBrowserDesktopPlugin } from "./browser/index.ts";
import { registerCalendarDesktopPlugin } from "./calendar/index.ts";
import { CLOUD_VM_PLUGIN_ID, registerCloudVmDesktopPlugin } from "./cloudVm/index.ts";
import { DIARY_PLUGIN_ID, registerDiaryDesktopPlugin } from "./diary/index.ts";
import { bindDesktopFocusRoomStore, desktopFocusRoomStore } from "./focus/roomFocusState.ts";
import { desktopHealthSummaryStore } from "./health/healthSummaryCache.ts";
import { createDesktopHostHttp, getDesktopHostHttpForClient, type DesktopHttpSource } from "./hostHttp.ts";
import { createDesktopHostUi } from "./hostUi.ts";
import { desktopJisrStatusStore } from "./jisr/jisrSummaryCache.ts";
import {
  getDesktopKernel,
  markDesktopKernelBoundStore,
  notifyDesktopKernelChange,
  setDesktopKernel,
  setDesktopMessageBlockResolver,
} from "./kernelRef.ts";
import { registerJobqDesktopPlugin } from "./jobq/index.ts";
import { registerLabDesktopPlugin } from "./lab/index.ts";
import { MEMORY_PLUGIN_ID, registerMemoryDesktopPlugin } from "./memory/index.ts";
import { desktopMemorySummaryStore } from "./memory/memorySummaryCache.ts";
import { registerOnboardingDesktopPlugin } from "./onboarding/index.ts";
import { desktopPerceiveSummaryStore } from "./perceive/perceiveSummaryCache.ts";
import type { PluginSlotComponentProps } from "./registry.ts";
import { bindTasksStateToWorkspace } from "./tasks/bindTasksState.ts";
import { registerTasksDesktopPlugin } from "./tasks/index.ts";
import { resetTasksState } from "./tasks/tasksStateStore.ts";

/** Shared singleton backing Wake settings and `@opensecond/ext-wake` live refreshes. */
export const desktopWakeSummaryStore: WakeSummaryStore = createWakeSummaryStore();

export { HOST_MESSAGE_BLOCKS_TOKEN, createDesktopHostHttp, getDesktopHostHttpForClient, type DesktopHttpSource };

/** Typed kernel service token exposing the active Desktop workspace store. */
export const DESKTOP_STORE_TOKEN = createServiceToken<StoreApi<WorkspaceState>>("desktop.workspaceStore");

/** Typed kernel service token exposing the passive Desktop performance buffer. */
export const DESKTOP_PERF_TOKEN = createServiceToken<ClientPerfBuffer>("desktop.perf");

export interface DesktopServices {
  readonly store?: StoreApi<WorkspaceState>;
  readonly perf?: ClientPerfBuffer;
  readonly http?: HostHttpClient;
  readonly storage?: HostStorage;
  readonly navigation?: HostNavigation;
  readonly ui?: HostUiBridge;
  readonly messageBlocks?: MessageBlockRegistry;
}

export interface CreateDesktopKernelOptions {
  readonly services?: Partial<DesktopServices>;
  readonly plugins?: readonly ClientPlugin[];
  readonly onPluginError?: (pluginId: string, event: ClientLifecycleEvent, error: unknown) => void;
  readonly onEventError?: (pluginId: string, event: ClientLiveEvent, error: unknown) => void;
}

type DesktopSlotComponent = ComponentType<PluginSlotComponentProps>;

const DEFAULT_STORAGE_PREFIX = "opensecond:host:";
const FOCUS_RAIL_OPEN_EVENT = "opensecond:focus-rail-open";

const SETTINGS_PANES: ReadonlySet<SettingsPane> = new Set(
  "ember appearance devices extensions connections sharing privacy advanced account chrome aboutYou credentials agents activity updates where".split(
    " ",
  ) as SettingsPane[],
);

const SIMPLE_ROUTE_KINDS: ReadonlySet<DesktopRoute["kind"]> = new Set(
  "approvals people appAccounts machines environment jobs scheduled connections connect gallery".split(" ") as DesktopRoute["kind"][],
);

const loadBuiltInSlots = () => import("./builtInSlotsLazy.ts");

const FOCUS_SLOT_LOADERS: readonly FocusExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "focus-stack-rail", loader: () => loadBuiltInSlots().then((m) => ({ default: m.FocusRightRail })) },
  { slotId: "focus-task-badge", loader: () => loadBuiltInSlots().then((m) => ({ default: m.FocusTaskBadge })) },
  { slotId: "focus-commands", loader: () => loadBuiltInSlots().then((m) => ({ default: m.FocusCommandPalette })) },
  { slotId: "focus-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.FocusSettingsPanel })) },
];

const HEALTH_SLOT_LOADERS: readonly HealthExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "health-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.HealthSettingsPanel })) },
  { slotId: "health-sidebar", loader: () => loadBuiltInSlots().then((m) => ({ default: m.HealthSidebarSection })) },
];

const BRIEFINGS_SLOT_LOADERS: readonly BriefingsExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "briefings-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.BriefingsSettingsPanel })) },
  { slotId: "briefings-sidebar", loader: () => loadBuiltInSlots().then((m) => ({ default: m.BriefingsSidebarSection })) },
];

const MEMORY_SLOT_LOADERS: readonly MemoryExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "memory-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.MemorySettingsPanel })) },
  { slotId: "memory-sidebar", loader: () => loadBuiltInSlots().then((m) => ({ default: m.MemorySidebarSection })) },
];

const PERCEIVE_SLOT_LOADERS: readonly PerceiveExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "perceive-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.PerceiveSettingsPanel })) },
];

const WAKE_SLOT_LOADERS: readonly WakeExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "wake-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.WakeSettingsPanel })) },
];

const JISR_SLOT_LOADERS: readonly JisrExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "jisr-settings", loader: () => loadBuiltInSlots().then((m) => ({ default: m.JisrSettingsPanel })) },
];

const defaultHostHttpByKernel = new WeakMap<ClientKernel, HostHttpClient>();
const slotOverridesByKernel = new WeakMap<ClientKernel, Map<string, ClientSlotLoader<DesktopSlotComponent>>>();
const runtimeExtensionIdsByKernel = new WeakMap<ClientKernel, Set<string>>();

const createDefaultDesktopRuntimeSlotLoader = (
  provider: DeclarativeViewProvider,
  entry: RuntimeExtensionEntry,
): ClientSlotLoader<DesktopSlotComponent> => {
  return async () => {
    const [{ createElement, useEffect }, { DeclarativeExtensionView }] = await Promise.all([
      import("react"),
      import("./DeclarativeExtensionView.tsx"),
    ]);
    const RuntimeExtensionSlotView: DesktopSlotComponent = () => {
      useEffect(() => {
        if (entry.hasView && "refresh" in provider && typeof provider.refresh === "function") {
          void (provider as { refresh: () => Promise<void> }).refresh().catch(() => undefined);
        }
      }, []);
      return createElement(DeclarativeExtensionView, {
        provider,
        testId: `runtime-ext-${entry.id}`,
      });
    };
    return { default: RuntimeExtensionSlotView };
  };
};

/** Unregisters all tracked drop-in runtime extensions from a Desktop kernel. */
export function clearDesktopRuntimeExtensions(kernel: ClientKernel): readonly string[] {
  const trackedIds = runtimeExtensionIdsByKernel.get(kernel);
  if (!trackedIds || trackedIds.size === 0) return [];
  const removed: string[] = [];
  for (const id of [...trackedIds]) {
    trackedIds.delete(id);
    if (kernel.unregisterPlugin(id)) {
      removed.push(id);
    }
  }
  if (removed.length > 0) {
    notifyDesktopKernelChange();
  }
  return removed;
}

/** Fetches `/api/plugins/runtime` and synchronizes drop-in runtime extensions onto a Desktop kernel. */
export async function syncDesktopRuntimeExtensions(
  kernel: ClientKernel,
  http: HostHttpClient,
  options: SyncRuntimeExtensionsOptions = {},
): Promise<SyncRuntimeExtensionsResult> {
  const existing = runtimeExtensionIdsByKernel.get(kernel);
  const trackedIds = options.trackedIds ?? existing ?? new Set<string>();
  if (!options.trackedIds && !existing) {
    runtimeExtensionIdsByKernel.set(kernel, trackedIds);
  }
  const result = await syncRuntimeExtensions(kernel, createRuntimeExtensionClient(http), {
    createSlotLoader: createDefaultDesktopRuntimeSlotLoader,
    ...options,
    trackedIds,
  });
  if (result.registered.length > 0 || result.unregistered.length > 0) {
    notifyDesktopKernelChange();
  }
  return result;
}

function resolveLazySlotLoaders<T extends { readonly slotId: string; readonly loader: ClientSlotLoader<DesktopSlotComponent> }>(
  kernel: ClientKernel,
  pluginId: string,
  defaults: readonly T[],
): readonly T[] {
  const overrides = slotOverridesByKernel.get(kernel);
  if (!overrides || overrides.size === 0) return defaults;
  return defaults.map((entry) => {
    const override = overrides.get(`${pluginId}:${entry.slotId}`);
    return override ? { ...entry, loader: override } : entry;
  });
}

/** Creates a safe `HostStorage` wrapping `localStorage` with try/catch and an in-memory fallback. */
export function createDesktopHostStorage(prefix = DEFAULT_STORAGE_PREFIX): HostStorage {
  const memory = new Map<string, unknown>();
  const withStorage = <T>(fn: (storage: Storage) => T): T | undefined => {
    try {
      return typeof localStorage === "undefined" ? undefined : fn(localStorage);
    } catch {
      return undefined;
    }
  };

  return {
    get<T = unknown>(key: string): T | undefined {
      const stored = withStorage((storage) => {
        const raw = storage.getItem(`${prefix}${key}`);
        return raw !== null ? (JSON.parse(raw) as T) : undefined;
      });
      if (stored !== undefined) return stored;
      return memory.has(key) ? (memory.get(key) as T) : undefined;
    },
    set<T = unknown>(key: string, value: T): void {
      memory.set(key, value);
      withStorage((storage) => {
        storage.setItem(`${prefix}${key}`, JSON.stringify(value));
      });
    },
    remove(key: string): void {
      memory.delete(key);
      withStorage((storage) => {
        storage.removeItem(`${prefix}${key}`);
      });
    },
    keys(): readonly string[] {
      const out = new Set<string>(memory.keys());
      withStorage((storage) => {
        for (let i = 0; i < storage.length; i += 1) {
          const fullKey = storage.key(i);
          if (fullKey && fullKey.startsWith(prefix)) {
            out.add(fullKey.slice(prefix.length));
          }
        }
      });
      return [...out];
    },
  };
}

function toSettingsPane(value: string | undefined): SettingsPane | undefined {
  if (!value) return undefined;
  return SETTINGS_PANES.has(value as SettingsPane) ? (value as SettingsPane) : undefined;
}

function toExtensionRouteParams(params?: Readonly<Record<string, unknown>>): Record<string, string> | undefined {
  if (!params) return undefined;
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(params)) {
    if (typeof value === "string") out[key] = value;
    else if (typeof value === "number" || typeof value === "boolean") out[key] = String(value);
  }
  return Object.keys(out).length > 0 ? out : undefined;
}

/** Creates a `HostNavigation` adapter mapping extension route and settings requests onto Desktop's store router. */
export function createDesktopHostNavigation(
  getStore: () => StoreApi<WorkspaceState> | undefined,
  getKernel: () => ClientKernel | null = getDesktopKernel,
): HostNavigation {
  const openSettings = (target: HostSettingsTarget): void => {
    if (target.section) {
      try {
        if (typeof sessionStorage !== "undefined") {
          sessionStorage.setItem("opensecond:reveal", target.section);
        }
      } catch {
        // Ignore unavailable sessionStorage.
      }
    }
    const store = getStore();
    if (!store) return;
    const pane = toSettingsPane(target.pane) ?? (target.pluginId ? "connections" : undefined);
    store.getState().navigate({
      kind: "settings",
      ...(pane ? { pane } : {}),
      ...(target.pluginId ? { pluginId: target.pluginId } : {}),
    });
  };

  const openRoute = (routeId: string, params?: Readonly<Record<string, unknown>>): void => {
    const store = getStore();
    if (!store) return;
    const state = store.getState();

    if (routeId === "Account" || routeId === "account") {
      openSettings({ pane: "account" });
      return;
    }
    if (routeId === "settings") {
      openSettings({
        ...(typeof params?.pane === "string" ? { pane: params.pane } : {}),
        ...(typeof params?.section === "string" ? { section: params.section } : {}),
        ...(typeof params?.pluginId === "string" ? { pluginId: params.pluginId } : {}),
      });
      return;
    }
    if (routeId === "Focus" || routeId === "focus") {
      const roomId = typeof params?.roomId === "number" && Number.isFinite(params.roomId) ? params.roomId : state.activeRoom;
      state.navigate({ kind: "room", roomId });
      if (typeof window !== "undefined") {
        window.dispatchEvent(
          new CustomEvent(FOCUS_RAIL_OPEN_EVENT, {
            detail: { roomId, ...(params?.openCreate === true ? { openCreate: true } : {}) },
          }),
        );
      }
      return;
    }
    if (routeId === "room") {
      const roomId = typeof params?.roomId === "number" && Number.isFinite(params.roomId) ? params.roomId : state.activeRoom;
      state.navigate({ kind: "room", roomId });
      return;
    }
    if (SIMPLE_ROUTE_KINDS.has(routeId as DesktopRoute["kind"])) {
      state.navigate({ kind: routeId } as DesktopRoute);
      return;
    }
    const kernel = getKernel();
    if (!kernel) return;
    const isRegisteredExtensionRoute =
      Boolean(kernel.resolveRoute(routeId)) ||
      kernel.listPlugins().some((record) => record.enabled && (record.manifest.routes?.some((r) => r.routeId === routeId) ?? false));
    if (isRegisteredExtensionRoute) {
      const strParams = toExtensionRouteParams(params);
      state.navigate({
        kind: "extension",
        routeId,
        ...(strParams ? { params: strParams } : {}),
      });
      return;
    }
    const aliasMatch = typeof kernel.resolveRouteByAlias === "function" ? kernel.resolveRouteByAlias(routeId) : undefined;
    if (aliasMatch) {
      const extraParams = toExtensionRouteParams(params);
      const merged = { ...aliasMatch.params, ...(extraParams ?? {}) };
      state.navigate({
        kind: "extension",
        routeId: aliasMatch.routeId,
        ...(Object.keys(merged).length > 0 ? { params: merged } : {}),
      });
    }
  };

  return {
    openRoute,
    openSettings,
    goBack: () => {
      getStore()?.getState().goBack();
    },
  };
}

function resolveKernelPreview(kernel: ClientKernel): boolean {
  const store = kernel.getService(DESKTOP_STORE_TOKEN);
  return store ? store.getState().connectionMode === "preview" : false;
}

function resolveKernelHttp(kernel: ClientKernel): HostHttpClient | undefined {
  const registered = kernel.getService(HOST_HTTP_TOKEN);
  if (registered !== undefined && registered !== defaultHostHttpByKernel.get(kernel)) {
    return registered;
  }
  const store = kernel.getService(DESKTOP_STORE_TOKEN);
  if (!store) return undefined;
  const state = store.getState();
  if (state.connectionMode === "preview") return undefined;
  const client = state.getClient();
  return client ? getDesktopHostHttpForClient(client) : undefined;
}

function ensureDesktopServices(kernel: ClientKernel, services?: Partial<DesktopServices>): void {
  if (services?.perf !== undefined) {
    kernel.registerService(DESKTOP_PERF_TOKEN, services.perf);
  } else if (!kernel.hasService(DESKTOP_PERF_TOKEN)) {
    kernel.registerService(DESKTOP_PERF_TOKEN, desktopPerf);
  }
  if (services?.store !== undefined) {
    kernel.registerService(DESKTOP_STORE_TOKEN, services.store);
  }
  if (services?.http !== undefined) {
    kernel.registerService(HOST_HTTP_TOKEN, services.http);
  } else if (!kernel.hasService(HOST_HTTP_TOKEN)) {
    const defaultHttp = createDesktopHostHttp(() => kernel.getService(DESKTOP_STORE_TOKEN)?.getState().getClient());
    defaultHostHttpByKernel.set(kernel, defaultHttp);
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp);
  }
  if (services?.storage !== undefined || !kernel.hasService(HOST_STORAGE_TOKEN)) {
    kernel.registerService(HOST_STORAGE_TOKEN, services?.storage ?? createDesktopHostStorage());
  }
  if (services?.navigation !== undefined || !kernel.hasService(HOST_NAVIGATION_TOKEN)) {
    kernel.registerService(
      HOST_NAVIGATION_TOKEN,
      services?.navigation ??
        createDesktopHostNavigation(
          () => kernel.getService(DESKTOP_STORE_TOKEN),
          () => kernel,
        ),
    );
  }
  if (services?.ui !== undefined || !kernel.hasService(HOST_UI_TOKEN)) {
    kernel.registerService(HOST_UI_TOKEN, services?.ui ?? createDesktopHostUi());
  }
  if (services?.messageBlocks !== undefined || !kernel.hasService(HOST_MESSAGE_BLOCKS_TOKEN)) {
    kernel.registerService(HOST_MESSAGE_BLOCKS_TOKEN, services?.messageBlocks ?? createMessageBlockRegistry());
  }
}

function bindDesktopFocusRoomStoreToKernel(kernel: ClientKernel): void {
  bindDesktopFocusRoomStore({
    getHttp: () => resolveKernelHttp(kernel),
    isPreview: () => resolveKernelPreview(kernel),
  });
}

/** Registers all 19 built-in Desktop extensions onto `kernel` using canonical Desktop manifests and lazy dynamic imports. */
export function registerDesktopExtensions(kernel: ClientKernel): void {
  const hasPlugin = (id: string): boolean => kernel.listPlugins().some((entry) => entry.manifest.id === id);

  registerAgentsDesktopPlugin(kernel);

  if (!hasPlugin(FOCUS_PLUGIN_ID)) {
    kernel.registerPlugin(
      createFocusExtension<DesktopSlotComponent>({
        manifest: createFocusDesktopManifest(),
        store: desktopFocusRoomStore,
        getHttp: () => resolveKernelHttp(kernel),
        preview: () => resolveKernelPreview(kernel),
        slots: FOCUS_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(HEALTH_PLUGIN_ID)) {
    const manifest = createHealthDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createHealthExtension } = await import("@opensecond/ext-health/plugin");
      return createHealthExtension<DesktopSlotComponent>({
        manifest,
        store: desktopHealthSummaryStore,
        getHttp: () => resolveKernelHttp(kernel),
        slots: resolveLazySlotLoaders(kernel, HEALTH_PLUGIN_ID, HEALTH_SLOT_LOADERS),
      });
    });
  }

  if (!hasPlugin(BRIEFINGS_PLUGIN_ID)) {
    const manifest = createBriefingsDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createBriefingsExtension } = await import("@opensecond/ext-briefings/plugin");
      return createBriefingsExtension<DesktopSlotComponent>({
        manifest,
        store: desktopBriefingsSummaryStore,
        getHttp: () => resolveKernelHttp(kernel),
        slots: resolveLazySlotLoaders(kernel, BRIEFINGS_PLUGIN_ID, BRIEFINGS_SLOT_LOADERS),
      });
    });
  }

  registerMemoryDesktopPlugin(
    kernel,
    () => resolveKernelHttp(kernel),
    () => resolveLazySlotLoaders(kernel, MEMORY_PLUGIN_ID, MEMORY_SLOT_LOADERS),
  );

  if (!hasPlugin(PERCEIVE_PLUGIN_ID)) {
    const manifest = createPerceiveDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createPerceiveExtension } = await import("@opensecond/ext-perceive/plugin");
      return createPerceiveExtension<DesktopSlotComponent>({
        manifest,
        store: desktopPerceiveSummaryStore,
        getHttp: () => resolveKernelHttp(kernel),
        slots: resolveLazySlotLoaders(kernel, PERCEIVE_PLUGIN_ID, PERCEIVE_SLOT_LOADERS),
      });
    });
  }

  if (!hasPlugin(WAKE_PLUGIN_ID)) {
    const manifest = createWakeDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createWakeExtension } = await import("@opensecond/ext-wake/plugin");
      return createWakeExtension<DesktopSlotComponent>({
        manifest,
        store: desktopWakeSummaryStore,
        getHttp: () => resolveKernelHttp(kernel),
        slots: resolveLazySlotLoaders(kernel, WAKE_PLUGIN_ID, WAKE_SLOT_LOADERS),
      });
    });
  }

  if (!hasPlugin(JISR_PLUGIN_ID)) {
    const manifest = createJisrDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createJisrExtension } = await import("@opensecond/ext-connectors/plugin");
      return createJisrExtension<DesktopSlotComponent>({
        manifest,
        store: desktopJisrStatusStore,
        getHttp: () => resolveKernelHttp(kernel),
        slots: resolveLazySlotLoaders(kernel, JISR_PLUGIN_ID, JISR_SLOT_LOADERS),
      });
    });
  }

  if (!hasPlugin(DARK_PLUGIN_ID)) {
    const manifest = createDarkDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createDarkExtension } = await import("@opensecond/ext-dark/plugin");
      return createDarkExtension<DesktopSlotComponent>({
        manifest,
        getHttp: () => resolveKernelHttp(kernel),
      });
    });
  }

  registerBrowserDesktopPlugin(kernel, () => resolveKernelHttp(kernel));
  registerCalendarDesktopPlugin(kernel);
  registerCloudVmDesktopPlugin(kernel, () => resolveKernelHttp(kernel));
  registerDiaryDesktopPlugin(kernel, () => resolveKernelHttp(kernel));
  registerJobqDesktopPlugin(kernel);
  registerLabDesktopPlugin(kernel);

  const lazyExtensionManifest = (
    createManifest: (overrides: Partial<ClientPluginManifest>) => ClientPluginManifest,
    activationEvents: readonly ClientActivationEvent[],
  ): ClientPluginManifest =>
    createManifest({
      platforms: ["desktop"],
      serverManaged: true,
      defaultEnabled: true,
      capabilities: ["lifecycle", "services", "events"],
      activationEvents,
    });

  if (!hasPlugin(COMPACT_PLUGIN_ID)) {
    const manifest = lazyExtensionManifest(createCompactManifest, ["onSlot:settings_panel", "onEvent:compact.*"]);
    kernel.registerLazyPlugin(manifest, async () => {
      const { createCompactExtension } = await import("@opensecond/ext-compact/plugin");
      return createCompactExtension<DesktopSlotComponent>({
        manifest,
        getHttp: () => resolveKernelHttp(kernel),
      });
    });
  }

  registerOnboardingDesktopPlugin(kernel, () => resolveKernelHttp(kernel));

  if (!hasPlugin(ROUTINES_PLUGIN_ID)) {
    const manifest = lazyExtensionManifest(createRoutinesManifest, ["onSlot:settings_panel", "onEvent:routines.*"]);
    kernel.registerLazyPlugin(manifest, async () => {
      const { createRoutinesExtension } = await import("@opensecond/ext-routines/plugin");
      return createRoutinesExtension<DesktopSlotComponent>({
        manifest,
        getHttp: () => resolveKernelHttp(kernel),
      });
    });
  }

  registerTasksDesktopPlugin(kernel);

  if (!hasPlugin(THEME_PLUGIN_ID)) {
    const manifest = createThemeDesktopManifest();
    kernel.registerLazyPlugin(manifest, async () => {
      const { createThemeExtension } = await import("@opensecond/ext-theme/plugin");
      return createThemeExtension<DesktopSlotComponent>({
        manifest,
        getHttp: () => resolveKernelHttp(kernel),
      });
    });
  }
}

/** Creates a Desktop `ClientKernel` instance with host SDK services, fault-isolated error accounting, and default extensions. */
export function createDesktopKernel(options: CreateDesktopKernelOptions = {}): ClientKernel {
  const perf = options.services?.perf ?? desktopPerf;
  const rawKernel = createClientKernel({
    platform: "desktop",
    onPluginError:
      options.onPluginError ??
      (() => {
        perf.incrementCounter("plugin_error");
      }),
    onEventError:
      options.onEventError ??
      (() => {
        perf.incrementCounter("plugin_error");
      }),
  });
  const slotOverrides = new Map<string, ClientSlotLoader<DesktopSlotComponent>>();
  const kernel: ClientKernel = {
    ...rawKernel,
    registerSlot<TComponent = unknown>(pluginId: string, slotId: string, loader: ClientSlotLoader<TComponent>): void {
      const key = `${pluginId}:${slotId}`;
      if (rawKernel.isPluginActivated(pluginId)) {
        slotOverrides.set(key, loader as ClientSlotLoader<DesktopSlotComponent>);
        rawKernel.registerSlot(pluginId, slotId, loader);
        return;
      }
      const pending = rawKernel.listPlugins().find((entry) => entry.manifest.id === pluginId && entry.activated === false);
      const declaresSlot = pending?.manifest.uiSlots?.some((decl) => decl.slotId === slotId) ?? false;
      if (!pending || !declaresSlot) {
        rawKernel.registerSlot(pluginId, slotId, loader);
        return;
      }
      slotOverrides.set(key, loader as ClientSlotLoader<DesktopSlotComponent>);
      rawKernel
        .activatePlugin(pluginId)
        .then((activated) => {
          if (activated && slotOverrides.get(key) === loader) {
            rawKernel.registerSlot(pluginId, slotId, loader);
          }
        })
        .catch(() => undefined);
    },
    unregisterSlot(pluginId: string, slotId: string): boolean {
      slotOverrides.delete(`${pluginId}:${slotId}`);
      return rawKernel.unregisterSlot(pluginId, slotId);
    },
    unregisterPlugin(pluginId: string): boolean {
      for (const key of [...slotOverrides.keys()]) {
        if (key.startsWith(`${pluginId}:`)) {
          slotOverrides.delete(key);
        }
      }
      return rawKernel.unregisterPlugin(pluginId);
    },
  };
  slotOverridesByKernel.set(kernel, slotOverrides);
  ensureDesktopServices(kernel, { ...options.services, perf });

  if (options.plugins !== undefined) {
    for (const plugin of options.plugins) {
      kernel.registerPlugin(plugin);
    }
  } else {
    registerDesktopExtensions(kernel);
  }
  return kernel;
}

function activateDesktopKernelRef(kernel: ClientKernel): void {
  bindDesktopFocusRoomStoreToKernel(kernel);
  setDesktopKernel(kernel);
  setDesktopMessageBlockResolver((kind) => kernel.getService(HOST_MESSAGE_BLOCKS_TOKEN)?.resolve(kind));
}

/** Shared Desktop microkernel host instance bound by `WorkspaceShell`. */
export let desktopKernel: ClientKernel = createDesktopKernel();
activateDesktopKernelRef(desktopKernel);

/** Dispatches a normalized lifecycle event to all enabled plugins on `desktopKernel`. */
export function dispatchDesktopLifecycle(event: ClientLifecycleEvent): Promise<LifecycleDispatchResult> {
  return desktopKernel.dispatchLifecycle(event);
}

/** Replaces the shared `desktopKernel` with a fresh instance for deterministic test isolation. */
export function resetDesktopKernelForTests(options: CreateDesktopKernelOptions = {}): ClientKernel {
  desktopFocusRoomStore.reset();
  desktopHealthSummaryStore.reset();
  desktopBriefingsSummaryStore.reset();
  desktopMemorySummaryStore.reset();
  desktopPerceiveSummaryStore.reset();
  desktopWakeSummaryStore.reset();
  desktopJisrStatusStore.reset();
  resetTasksState();
  desktopKernel = createDesktopKernel(options);
  activateDesktopKernelRef(desktopKernel);
  return desktopKernel;
}

/** Maps a Desktop online bit and optional connection/link kind onto the shared client-kernel enum. */
export function toDesktopNetworkLink(
  online: boolean,
  kind?: ConnectionMode | ClientNetworkLinkKind | "none" | null,
): ClientNetworkLinkKind {
  if (!online || kind === "no_internet" || kind === "offline" || kind === "none") return "offline";
  if (kind === "wifi" || kind === "cellular" || kind === "ethernet") return kind;
  return "unknown";
}

function findNewPluginEvents(prev: readonly PluginLiveEvent[], next: readonly PluginLiveEvent[]): readonly PluginLiveEvent[] {
  if (next.length === 0) return [];
  if (prev.length === 0) return next;
  const maxOverlap = Math.min(prev.length, next.length);
  for (let overlap = maxOverlap; overlap >= 1; overlap -= 1) {
    const prevStart = prev.length - overlap;
    let matched = true;
    for (let i = 0; i < overlap; i += 1) {
      if (prev[prevStart + i] !== next[i]) {
        matched = false;
        break;
      }
    }
    if (matched) {
      return next.slice(overlap);
    }
  }
  return next;
}

export interface BindDesktopKernelLifecycleOptions {
  readonly kernel?: ClientKernel;
  readonly dispatch?: (event: ClientLifecycleEvent) => Promise<LifecycleDispatchResult>;
  readonly emitBoot?: boolean;
  readonly syncRuntimeExtensionsOnConnect?: boolean;
  readonly win?: Pick<Window, "addEventListener" | "removeEventListener">;
  readonly doc?: Pick<Document, "hidden" | "addEventListener" | "removeEventListener"> & { hasFocus?: () => boolean };
  readonly getNavigatorOnline?: () => boolean;
  readonly getNetworkKind?: () => ClientNetworkLinkKind | "none" | null | undefined;
  readonly onDispatchError?: (where: string, cause: unknown) => void;
}

function defaultNavigatorOnline(): boolean {
  return typeof navigator === "undefined" || typeof navigator.onLine !== "boolean" ? true : navigator.onLine;
}

function activeServerId(state: WorkspaceState): string | null {
  if (state.connectionMode === "preview" || state.connectionMode === "signed_out") return null;
  return state.activeUrl ?? state.primaryUrl ?? null;
}

const SERVER_TO_DESKTOP_PLUGIN_ALIASES: readonly (readonly [serverId: string, desktopId: string])[] = [
  ["notes", DIARY_PLUGIN_ID],
  ["hands", BROWSER_PLUGIN_ID],
  ["provisioning", CLOUD_VM_PLUGIN_ID],
];

function normalizeServerPluginsForDesktop(descriptors: readonly PluginDescriptor[]): readonly ServerPluginDescriptor[] {
  let extras: ServerPluginDescriptor[] | null = null;
  for (const [serverId, desktopId] of SERVER_TO_DESKTOP_PLUGIN_ALIASES) {
    if (descriptors.some((d) => d.id === desktopId)) continue;
    const source = descriptors.find((d) => d.id === serverId);
    if (!source) continue;
    extras ??= [];
    extras.push({ id: desktopId, enabled: source.enabled });
  }
  return extras ? [...descriptors, ...extras] : descriptors;
}

/**
 * Binds Desktop workspace store transitions, server plugin enablement, live plugin events,
 * and DOM visibility/focus/online events to the client microkernel host.
 */
export function bindDesktopKernelLifecycle(store: StoreApi<WorkspaceState>, options: BindDesktopKernelLifecycleOptions = {}): () => void {
  const kernel = options.kernel ?? desktopKernel;
  const dispatch = options.dispatch ?? ((event: ClientLifecycleEvent) => kernel.dispatchLifecycle(event));
  const getNavigatorOnline = options.getNavigatorOnline ?? defaultNavigatorOnline;
  const getNetworkKind = options.getNetworkKind ?? (() => undefined);
  const win = options.win ?? (typeof window !== "undefined" ? window : undefined);
  const doc = options.doc ?? (typeof document !== "undefined" ? document : undefined);

  ensureDesktopServices(kernel, { store });

  if (kernel === desktopKernel) {
    activateDesktopKernelRef(kernel);
  }

  const unmarkBound = markDesktopKernelBoundStore(store);
  const unbindTasksState = bindTasksStateToWorkspace(store);

  const emit = (event: ClientLifecycleEvent): void => {
    dispatch(event).catch((cause: unknown) => {
      options.onDispatchError?.(event.type, cause);
    });
  };

  let activeRuntimeAbort: AbortController | null = null;
  let lastRuntimeSyncedServerId: string | null = null;
  let disposed = false;

  const abortRuntimeSync = (): void => {
    activeRuntimeAbort?.abort();
    activeRuntimeAbort = null;
  };

  const maybeSyncRuntimeExtensions = (state: WorkspaceState, force = false): void => {
    if (disposed || options.syncRuntimeExtensionsOnConnect === false) return;
    const serverId = activeServerId(state);
    if (!serverId || !state.pluginsLoaded) return;
    if (!force && serverId === lastRuntimeSyncedServerId) return;
    const client = state.getClient();
    if (!client) return;
    abortRuntimeSync();
    lastRuntimeSyncedServerId = serverId;
    const controller = new AbortController();
    activeRuntimeAbort = controller;
    syncDesktopRuntimeExtensions(kernel, getDesktopHostHttpForClient(client), {
      signal: controller.signal,
    })
      .catch(() => {
        // Ignore servers that do not expose `/api/plugins/runtime` or transient offline errors.
      })
      .finally(() => {
        if (activeRuntimeAbort === controller) {
          activeRuntimeAbort = null;
        }
      });
  };

  const syncPluginsIfReady = (state: WorkspaceState): void => {
    if (state.pluginsLoaded || state.plugins.length > 0) {
      kernel.syncServerPlugins(normalizeServerPluginsForDesktop(state.plugins));
    }
    maybeSyncRuntimeExtensions(state);
  };

  const readNetwork = (state: WorkspaceState, forceOffline = false): { online: boolean; link: ClientNetworkLinkKind } => {
    const online = !forceOffline && getNavigatorOnline() && state.connectionMode !== "no_internet" && state.connectionMode !== "offline";
    const rawKind = state.connectionMode === "no_internet" || state.connectionMode === "offline" ? state.connectionMode : getNetworkKind();
    return { online, link: toDesktopNetworkLink(online, rawKind) };
  };

  const initial = store.getState();
  syncPluginsIfReady(initial);
  let lastPluginEvents: readonly PluginLiveEvent[] = initial.pluginEvents;
  let lastServerId = activeServerId(initial);
  let { online: lastOnline, link: lastLink } = readNetwork(initial);
  let lastForeground = doc ? !doc.hidden && (typeof doc.hasFocus === "function" ? doc.hasFocus() : true) : true;

  const checkNetwork = (state: WorkspaceState, forceOffline = false): void => {
    const next = readNetwork(state, forceOffline);
    if (next.online === lastOnline && next.link === lastLink) return;
    lastOnline = next.online;
    lastLink = next.link;
    emit({ type: "network_change", online: next.online, link: next.link });
  };

  const setForeground = (nextForeground: boolean): void => {
    if (nextForeground === lastForeground) return;
    lastForeground = nextForeground;
    emit({ type: nextForeground ? "foreground" : "background" });
  };

  if (options.emitBoot !== false) {
    emit({ type: "boot", serverId: lastServerId });
  }

  const unsubStore = store.subscribe((now, before) => {
    const nextServerId = activeServerId(now);
    let serverChanged = false;
    if (before.connectionMode !== "signed_out" && now.connectionMode === "signed_out") {
      const previousServerId = lastServerId ?? activeServerId(before);
      lastServerId = null;
      lastRuntimeSyncedServerId = null;
      abortRuntimeSync();
      clearDesktopRuntimeExtensions(kernel);
      emit({ type: "sign_out", previousServerId });
      serverChanged = true;
    } else if (nextServerId !== lastServerId) {
      const previousServerId = lastServerId;
      lastServerId = nextServerId;
      lastRuntimeSyncedServerId = null;
      abortRuntimeSync();
      clearDesktopRuntimeExtensions(kernel);
      emit({ type: "server_change", previousServerId, serverId: nextServerId });
      serverChanged = true;
    }

    if (now.plugins !== before.plugins || now.pluginsLoaded !== before.pluginsLoaded) {
      syncPluginsIfReady(now);
    } else if (serverChanged && nextServerId) {
      maybeSyncRuntimeExtensions(now, true);
    }

    if (now.pluginEvents !== lastPluginEvents) {
      const added = findNewPluginEvents(lastPluginEvents, now.pluginEvents);
      lastPluginEvents = now.pluginEvents;
      for (const evt of added) {
        const liveEvent = {
          topic: evt.topic,
          pluginId: evt.pluginId,
          payload: evt.payload,
          emittedAt: evt.emittedAt,
        };
        if (
          !kernel.isPluginActivated(evt.pluginId) &&
          kernel.listPlugins().some((entry) => entry.manifest.id === evt.pluginId && entry.enabled && entry.activated === false)
        ) {
          kernel
            .activateForEvent(`onEvent:${evt.pluginId}.*`)
            .then((activated) => {
              if (activated.length > 0) {
                kernel.emitEvent(liveEvent);
              }
            })
            .catch(() => undefined);
          continue;
        }
        kernel.emitEvent(liveEvent);
      }
    }

    checkNetwork(now);
  });

  const onOnline = (): void => checkNetwork(store.getState(), false);
  const onOffline = (): void => checkNetwork(store.getState(), true);
  const onVisibilityChange = (): void => setForeground(doc ? !doc.hidden : true);
  const onFocus = (): void => setForeground(doc ? !doc.hidden : true);
  const onBlur = (): void => setForeground(false);

  win?.addEventListener("online", onOnline);
  win?.addEventListener("offline", onOffline);
  win?.addEventListener("focus", onFocus);
  win?.addEventListener("blur", onBlur);
  doc?.addEventListener("visibilitychange", onVisibilityChange);

  return () => {
    disposed = true;
    abortRuntimeSync();
    unbindTasksState();
    unmarkBound();
    unsubStore();
    win?.removeEventListener("online", onOnline);
    win?.removeEventListener("offline", onOffline);
    win?.removeEventListener("focus", onFocus);
    win?.removeEventListener("blur", onBlur);
    doc?.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
