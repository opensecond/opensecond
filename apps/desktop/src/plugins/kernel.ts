import type { ComponentType } from "react";
import {
  HOST_HTTP_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  createClientKernel,
  createServiceToken,
  type ClientKernel,
  type ClientLifecycleEvent,
  type ClientLiveEvent,
  type ClientNetworkLinkKind,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientUiSlotDecl,
  type HostHttpClient,
  type HostNavigation,
  type HostSettingsTarget,
  type HostStorage,
  type LifecycleDispatchResult,
} from "@opensecond/client-kernel";
import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import { BRIEFINGS_PLUGIN_ID, createBriefingsExtension, type BriefingsExtensionSlotRegistration } from "@opensecond/ext-briefings";
import { DARK_PLUGIN_ID, createDarkExtension } from "@opensecond/ext-dark";
import { FOCUS_PLUGIN_ID, createFocusExtension, type FocusExtensionSlotRegistration } from "@opensecond/ext-focus";
import { HEALTH_PLUGIN_ID, createHealthExtension, type HealthExtensionSlotRegistration } from "@opensecond/ext-health";
import { JISR_PLUGIN_ID, createJisrExtension, type JisrExtensionSlotRegistration } from "@opensecond/ext-jisr";
import { MEMORY_PLUGIN_ID, createMemoryExtension, type MemoryExtensionSlotRegistration } from "@opensecond/ext-memory";
import { PERCEIVE_PLUGIN_ID, createPerceiveExtension, type PerceiveExtensionSlotRegistration } from "@opensecond/ext-perceive";
import { WAKE_PLUGIN_ID, createWakeExtension, type WakeExtensionSlotRegistration } from "@opensecond/ext-wake";
import type { StoreApi } from "zustand/vanilla";
import type { PluginLiveEvent } from "@/api/types.ts";
import type { DesktopRoute, SettingsPane } from "@/app/routes.ts";
import { desktopPerf } from "@/state/clientPerf.ts";
import type { ConnectionMode, WorkspaceState } from "@/state/workspaceStore/types.ts";
import { desktopBriefingsSummaryStore } from "./briefings/briefingsSummaryCache.ts";
import { desktopDarkSummaryStore } from "./dark/darkSummaryCache.ts";
import { bindDesktopFocusRoomStore, desktopFocusRoomStore } from "./focus/roomFocusState.ts";
import { desktopHealthSummaryStore } from "./health/healthSummaryCache.ts";
import { createDesktopHostHttp, getDesktopHostHttpForClient, type DesktopHttpSource } from "./hostHttp.ts";
import { desktopJisrStatusStore } from "./jisr/jisrSummaryCache.ts";
import { markDesktopKernelBoundStore, setDesktopKernel } from "./kernelRef.ts";
import { desktopMemorySummaryStore } from "./memory/memorySummaryCache.ts";
import { desktopPerceiveSummaryStore } from "./perceive/perceiveSummaryCache.ts";
import type { PluginSlotComponentProps } from "./registry.ts";

export { createDesktopHostHttp, getDesktopHostHttpForClient, type DesktopHttpSource };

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

const SETTINGS_PANES: ReadonlySet<SettingsPane> = new Set<SettingsPane>([
  "ember",
  "appearance",
  "devices",
  "connections",
  "sharing",
  "privacy",
  "advanced",
  "account",
  "chrome",
  "aboutYou",
  "credentials",
  "agents",
  "activity",
  "updates",
  "where",
]);

const SIMPLE_ROUTE_KINDS: ReadonlySet<DesktopRoute["kind"]> = new Set<DesktopRoute["kind"]>([
  "needs",
  "tasks",
  "approvals",
  "projects",
  "goals",
  "people",
  "report",
  "memory",
  "teammates",
  "appAccounts",
  "machines",
  "environment",
  "jobs",
  "scheduled",
  "connections",
  "calendar",
  "diary",
  "note",
  "browser",
  "onboarding",
  "connect",
  "gallery",
  "lab",
]);

const FOCUS_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "right_rail", slotId: "focus-stack-rail", title: "Focus Stack & Plan DAG", priority: 80 },
  { slot: "task_badge", slotId: "focus-task-badge", title: "Focus Frontier", priority: 80 },
  { slot: "command_palette", slotId: "focus-commands", title: "Focus Stack Actions", priority: 80 },
  { slot: "settings_panel", slotId: "focus-settings", title: "Focus Engine", priority: 60 },
];

const FOCUS_SLOT_LOADERS: readonly FocusExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "focus-stack-rail", loader: () => import("./focus/FocusRightRail.tsx") },
  { slotId: "focus-task-badge", loader: () => import("./focus/FocusTaskBadge.tsx") },
  { slotId: "focus-commands", loader: () => import("./focus/FocusCommandPalette.tsx") },
  { slotId: "focus-settings", loader: () => import("./focus/FocusSettingsPanel.tsx") },
];

const HEALTH_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "settings_panel", slotId: "health-settings", title: "Personal Health & Screen Time", priority: 55 },
  { slot: "sidebar_section", slotId: "health-sidebar", title: "Health", priority: 40 },
];

const HEALTH_SLOT_LOADERS: readonly HealthExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "health-settings", loader: () => import("./health/HealthSettingsPanel.tsx") },
  { slotId: "health-sidebar", loader: () => import("./health/HealthSidebarSection.tsx") },
];

const BRIEFINGS_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "settings_panel", slotId: "briefings-settings", title: "Briefings & Digests", priority: 55 },
  { slot: "sidebar_section", slotId: "briefings-sidebar", title: "Briefings", priority: 50 },
];

const BRIEFINGS_SLOT_LOADERS: readonly BriefingsExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "briefings-settings", loader: () => import("./briefings/BriefingsSettingsPanel.tsx") },
  { slotId: "briefings-sidebar", loader: () => import("./briefings/BriefingsSidebarSection.tsx") },
];

const MEMORY_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "settings_panel", slotId: "memory-settings", title: "Memory & Retrieval", priority: 60 },
  { slot: "sidebar_section", slotId: "memory-sidebar", title: "Memory Cues", priority: 45 },
];

const MEMORY_SLOT_LOADERS: readonly MemoryExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "memory-settings", loader: () => import("./memory/MemorySettingsPanel.tsx") },
  { slotId: "memory-sidebar", loader: () => import("./memory/MemorySidebarSection.tsx") },
];

const PERCEIVE_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "settings_panel", slotId: "perceive-settings", title: "Perceive", priority: 50 },
];

const PERCEIVE_SLOT_LOADERS: readonly PerceiveExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "perceive-settings", loader: () => import("./perceive/PerceiveSettingsPanel.tsx") },
];

const WAKE_UI_SLOTS: readonly ClientUiSlotDecl[] = [{ slot: "settings_panel", slotId: "wake-settings", title: "Wake", priority: 45 }];

const WAKE_SLOT_LOADERS: readonly WakeExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "wake-settings", loader: () => import("./wake/WakeSettingsPanel.tsx") },
];

const JISR_UI_SLOTS: readonly ClientUiSlotDecl[] = [
  { slot: "settings_panel", slotId: "jisr-settings", title: "Jisr Bridges", priority: 40 },
];

const JISR_SLOT_LOADERS: readonly JisrExtensionSlotRegistration<DesktopSlotComponent>[] = [
  { slotId: "jisr-settings", loader: () => import("./jisr/JisrSettingsPanel.tsx") },
];

const defaultHostHttpByKernel = new WeakMap<ClientKernel, HostHttpClient>();

/** Creates a safe `HostStorage` wrapping `localStorage` with try/catch and an in-memory fallback. */
export function createDesktopHostStorage(prefix = DEFAULT_STORAGE_PREFIX): HostStorage {
  const memory = new Map<string, unknown>();

  const readLocalStorage = (): Storage | undefined => {
    try {
      return typeof localStorage === "undefined" ? undefined : localStorage;
    } catch {
      return undefined;
    }
  };

  return {
    get<T = unknown>(key: string): T | undefined {
      const storage = readLocalStorage();
      if (storage) {
        try {
          const raw = storage.getItem(`${prefix}${key}`);
          if (raw !== null) {
            return JSON.parse(raw) as T;
          }
        } catch {
          // Fall back to in-memory map if storage is unavailable or corrupted.
        }
      }
      if (!memory.has(key)) return undefined;
      return memory.get(key) as T;
    },
    set<T = unknown>(key: string, value: T): void {
      memory.set(key, value);
      const storage = readLocalStorage();
      if (storage) {
        try {
          storage.setItem(`${prefix}${key}`, JSON.stringify(value));
        } catch {
          // Keep value in memory when localStorage quota or security fails.
        }
      }
    },
    remove(key: string): void {
      memory.delete(key);
      const storage = readLocalStorage();
      if (storage) {
        try {
          storage.removeItem(`${prefix}${key}`);
        } catch {
          // Ignore storage removal errors.
        }
      }
    },
    keys(): readonly string[] {
      const out = new Set<string>(memory.keys());
      const storage = readLocalStorage();
      if (storage) {
        try {
          for (let i = 0; i < storage.length; i += 1) {
            const fullKey = storage.key(i);
            if (fullKey && fullKey.startsWith(prefix)) {
              out.add(fullKey.slice(prefix.length));
            }
          }
        } catch {
          // Ignore storage enumeration errors.
        }
      }
      return [...out];
    },
  };
}

function toSettingsPane(value: string | undefined): SettingsPane | undefined {
  if (!value) return undefined;
  return SETTINGS_PANES.has(value as SettingsPane) ? (value as SettingsPane) : undefined;
}

/** Creates a `HostNavigation` adapter mapping extension route and settings requests onto Desktop's store router. */
export function createDesktopHostNavigation(getStore: () => StoreApi<WorkspaceState> | undefined): HostNavigation {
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
    if (routeId === "task" && typeof params?.taskId === "number" && Number.isFinite(params.taskId)) {
      state.navigate({ kind: "task", taskId: params.taskId });
      return;
    }
    if (SIMPLE_ROUTE_KINDS.has(routeId as DesktopRoute["kind"])) {
      state.navigate({ kind: routeId } as DesktopRoute);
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

function resolveExtensionHttp(kernel: ClientKernel, ctx: ClientPluginContext): HostHttpClient | undefined {
  const registered = ctx.getService(HOST_HTTP_TOKEN);
  if (registered !== undefined && registered !== defaultHostHttpByKernel.get(kernel)) {
    return registered;
  }
  const store = ctx.getService(DESKTOP_STORE_TOKEN);
  if (!store) return undefined;
  const state = store.getState();
  if (state.connectionMode === "preview") return undefined;
  const client = state.getClient();
  return client ? getDesktopHostHttpForClient(client) : undefined;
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

function bindDesktopFocusRoomStoreToKernel(kernel: ClientKernel): void {
  bindDesktopFocusRoomStore({
    getHttp: () => resolveKernelHttp(kernel),
    isPreview: () => resolveKernelPreview(kernel),
  });
}

/** Registers all 8 built-in Desktop extensions onto `kernel` using shared live state stores. */
export function registerDesktopExtensions(kernel: ClientKernel): void {
  const hasPlugin = (id: string): boolean => kernel.listPlugins().some((entry) => entry.manifest.id === id);

  if (!hasPlugin(FOCUS_PLUGIN_ID)) {
    kernel.registerPlugin(
      createFocusExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: FOCUS_UI_SLOTS,
        },
        store: desktopFocusRoomStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        preview: () => resolveKernelPreview(kernel),
        slots: FOCUS_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(HEALTH_PLUGIN_ID)) {
    kernel.registerPlugin(
      createHealthExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: HEALTH_UI_SLOTS,
        },
        store: desktopHealthSummaryStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: HEALTH_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(BRIEFINGS_PLUGIN_ID)) {
    kernel.registerPlugin(
      createBriefingsExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: BRIEFINGS_UI_SLOTS,
        },
        store: desktopBriefingsSummaryStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: BRIEFINGS_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(MEMORY_PLUGIN_ID)) {
    kernel.registerPlugin(
      createMemoryExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: MEMORY_UI_SLOTS,
        },
        store: desktopMemorySummaryStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: MEMORY_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(PERCEIVE_PLUGIN_ID)) {
    kernel.registerPlugin(
      createPerceiveExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: PERCEIVE_UI_SLOTS,
        },
        store: desktopPerceiveSummaryStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: PERCEIVE_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(WAKE_PLUGIN_ID)) {
    kernel.registerPlugin(
      createWakeExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: WAKE_UI_SLOTS,
        },
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: WAKE_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(JISR_PLUGIN_ID)) {
    kernel.registerPlugin(
      createJisrExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          uiSlots: JISR_UI_SLOTS,
        },
        store: desktopJisrStatusStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
        slots: JISR_SLOT_LOADERS,
      }),
    );
  }

  if (!hasPlugin(DARK_PLUGIN_ID)) {
    kernel.registerPlugin(
      createDarkExtension<DesktopSlotComponent>({
        manifest: {
          platforms: ["desktop"],
          serverManaged: true,
          defaultEnabled: true,
          capabilities: ["lifecycle", "services", "events"],
        },
        store: desktopDarkSummaryStore,
        getHttp: (ctx) => resolveExtensionHttp(kernel, ctx),
      }),
    );
  }
}

/** Creates a Desktop `ClientKernel` instance with host SDK services, fault-isolated error accounting, and default extensions. */
export function createDesktopKernel(options: CreateDesktopKernelOptions = {}): ClientKernel {
  const perf = options.services?.perf ?? desktopPerf;
  const kernel = createClientKernel({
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
  kernel.registerService(DESKTOP_PERF_TOKEN, perf);
  if (options.services?.store !== undefined) {
    kernel.registerService(DESKTOP_STORE_TOKEN, options.services.store);
  }

  if (options.services?.http !== undefined) {
    kernel.registerService(HOST_HTTP_TOKEN, options.services.http);
  } else {
    const defaultHttp = createDesktopHostHttp(() => kernel.getService(DESKTOP_STORE_TOKEN)?.getState().getClient());
    defaultHostHttpByKernel.set(kernel, defaultHttp);
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp);
  }

  kernel.registerService(HOST_STORAGE_TOKEN, options.services?.storage ?? createDesktopHostStorage());
  kernel.registerService(
    HOST_NAVIGATION_TOKEN,
    options.services?.navigation ?? createDesktopHostNavigation(() => kernel.getService(DESKTOP_STORE_TOKEN)),
  );

  if (options.plugins !== undefined) {
    for (const plugin of options.plugins) {
      kernel.registerPlugin(plugin);
    }
  } else {
    registerDesktopExtensions(kernel);
  }
  return kernel;
}

/** Shared Desktop microkernel host instance bound by `WorkspaceShell`. */
export let desktopKernel: ClientKernel = createDesktopKernel();
bindDesktopFocusRoomStoreToKernel(desktopKernel);
setDesktopKernel(desktopKernel);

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
  desktopJisrStatusStore.reset();
  desktopDarkSummaryStore.reset();
  desktopKernel = createDesktopKernel(options);
  bindDesktopFocusRoomStoreToKernel(desktopKernel);
  setDesktopKernel(desktopKernel);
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

  kernel.registerService(DESKTOP_STORE_TOKEN, store);
  if (!kernel.hasService(DESKTOP_PERF_TOKEN)) {
    kernel.registerService(DESKTOP_PERF_TOKEN, desktopPerf);
  }
  if (!kernel.hasService(HOST_HTTP_TOKEN)) {
    const defaultHttp = createDesktopHostHttp(() => kernel.getService(DESKTOP_STORE_TOKEN)?.getState().getClient());
    defaultHostHttpByKernel.set(kernel, defaultHttp);
    kernel.registerService(HOST_HTTP_TOKEN, defaultHttp);
  }
  if (!kernel.hasService(HOST_STORAGE_TOKEN)) {
    kernel.registerService(HOST_STORAGE_TOKEN, createDesktopHostStorage());
  }
  if (!kernel.hasService(HOST_NAVIGATION_TOKEN)) {
    kernel.registerService(
      HOST_NAVIGATION_TOKEN,
      createDesktopHostNavigation(() => kernel.getService(DESKTOP_STORE_TOKEN)),
    );
  }

  if (kernel === desktopKernel) {
    bindDesktopFocusRoomStoreToKernel(kernel);
    setDesktopKernel(kernel);
  }

  const unmarkBound = markDesktopKernelBoundStore(store);

  const emit = (event: ClientLifecycleEvent): void => {
    dispatch(event).catch((cause: unknown) => {
      options.onDispatchError?.(event.type, cause);
    });
  };

  const syncPluginsIfReady = (state: WorkspaceState): void => {
    if (state.pluginsLoaded || state.plugins.length > 0) {
      kernel.syncServerPlugins(state.plugins);
    }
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
    if (now.plugins !== before.plugins || now.pluginsLoaded !== before.pluginsLoaded) {
      syncPluginsIfReady(now);
    }

    if (now.pluginEvents !== lastPluginEvents) {
      const added = findNewPluginEvents(lastPluginEvents, now.pluginEvents);
      lastPluginEvents = now.pluginEvents;
      for (const evt of added) {
        kernel.emitEvent({
          topic: evt.topic,
          pluginId: evt.pluginId,
          payload: evt.payload,
          emittedAt: evt.emittedAt,
        });
      }
    }

    const nextServerId = activeServerId(now);
    if (before.connectionMode !== "signed_out" && now.connectionMode === "signed_out") {
      const previousServerId = lastServerId ?? activeServerId(before);
      lastServerId = null;
      emit({ type: "sign_out", previousServerId });
    } else if (nextServerId !== lastServerId) {
      const previousServerId = lastServerId;
      lastServerId = nextServerId;
      emit({ type: "server_change", previousServerId, serverId: nextServerId });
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
    unmarkBound();
    unsubStore();
    win?.removeEventListener("online", onOnline);
    win?.removeEventListener("offline", onOffline);
    win?.removeEventListener("focus", onFocus);
    win?.removeEventListener("blur", onBlur);
    doc?.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
