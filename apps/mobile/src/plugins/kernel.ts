import {
  HOST_HTTP_TOKEN,
  HOST_MESSAGE_BLOCKS_TOKEN,
  HOST_NAVIGATION_TOKEN,
  HOST_STORAGE_TOKEN,
  HOST_UI_TOKEN,
  createClientKernel,
  createMessageBlockRegistry,
  type ClientKernel,
  type ClientLifecycleEvent,
  type ClientNetworkLinkKind,
  type ClientPlugin,
  type LifecycleDispatchResult,
  type MessageBlockRenderer,
  type ServerPluginDescriptor,
} from "@opensecond/client-kernel";
import { createMemoryHostStorage, type ClientLiveEvent, type HostHttpClient } from "@opensecond/client-kernel/host";
import type { StoreApi } from "zustand/vanilla";
import { toHostHttp } from "@/api/endpoints/hostHttp";
import type { OpenSecondHttp } from "@/api/http";
import type { NetworkLinkKind } from "@/connect/networkMonitor";
import { logError } from "@/log";
import { isNoInternet, type ConnectionState } from "@/state/connection";
import type { FallbackState } from "@/state/fallback";
import type { RoomSyncState } from "@/state/roomSync";
import type { SessionState } from "@/state/session";
import { agentsPlugin } from "./agents";
import { browserPlugin } from "./browser";
import { chatPlugin } from "./chat";
import { cloudVmPlugin } from "./cloud-vm";
import {
  clearMobileRuntimeExtensions,
  registerLazyMobileDeclarativeExtensions,
  syncMobileRuntimeExtensions,
} from "./declarativeExtensions";
import { diaryPlugin } from "./diary";
import { focusPlugin } from "./focus";
import { healthPlugin } from "./health";
import { jobqPlugin } from "./jobq";
import { createMobileHostUi } from "./hostUi";
import { opsPlugin } from "./ops";
import { roomsPlugin } from "./rooms";
import { settingsPlugin } from "./settings";
import { tasksPlugin } from "./tasks";
import { threadsPlugin } from "./threads";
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
  type MobileServices,
} from "./tokens";

/** Built-in mobile feature plugins registered in topological dependency order. */
export const BUILT_IN_MOBILE_PLUGINS: readonly ClientPlugin[] = [
  settingsPlugin,
  roomsPlugin,
  chatPlugin,
  threadsPlugin,
  tasksPlugin,
  diaryPlugin,
  healthPlugin,
  focusPlugin,
  opsPlugin,
  cloudVmPlugin,
  browserPlugin,
  jobqPlugin,
  agentsPlugin,
];

const MOBILE_SERVER_PLUGIN_ALIASES: readonly (readonly [serverId: string, clientId: string])[] = [
  ["notes", "diary"],
  ["hands", "browser"],
  ["provisioning", "cloud-vm"],
];

/**
 * Normalizes server `/api/plugins` descriptors onto Mobile client plugin IDs so server-side toggles for
 * `notes`, `hands`, and `provisioning` mirror cleanly onto `diary`, `browser`, and `cloud-vm`.
 */
export function normalizeServerPluginsForMobile(descriptors: readonly ServerPluginDescriptor[]): readonly ServerPluginDescriptor[] {
  const existingIds = new Set(descriptors.map((d) => d.id));
  const extra: ServerPluginDescriptor[] = [];
  for (const [serverId, clientId] of MOBILE_SERVER_PLUGIN_ALIASES) {
    if (existingIds.has(clientId)) continue;
    const match = descriptors.find((d) => d.id === serverId);
    if (match) {
      extra.push({ id: clientId, enabled: match.enabled });
    }
  }
  return extra.length > 0 ? [...descriptors, ...extra] : descriptors;
}

/** Syncs server plugin enablement onto `kernel` (defaults to `mobileKernel`) with Mobile server-to-client ID aliases. */
export function syncMobileServerPlugins(descriptors: readonly ServerPluginDescriptor[], kernel: ClientKernel = mobileKernel): void {
  kernel.syncServerPlugins(normalizeServerPluginsForMobile(descriptors));
}

export interface CreateMobileKernelOptions {
  readonly services?: Partial<MobileServices>;
  readonly plugins?: readonly ClientPlugin[];
  readonly onPluginError?: (pluginId: string, event: ClientLifecycleEvent, error: unknown) => void;
  readonly onEventError?: (pluginId: string, event: ClientLiveEvent, error: unknown) => void;
}

/** Adapts mobile's [`OpenSecondHttp`] transport to the framework-neutral [`HostHttpClient`] extension port. */
export function createMobileHostHttp(http: OpenSecondHttp): HostHttpClient {
  return toHostHttp(http);
}

/** Binds any provided mobile core services onto the corresponding typed kernel service tokens. */
export function bindMobileServices(kernel: ClientKernel, services: Partial<MobileServices>): void {
  if (services.api !== undefined) kernel.registerService(MOBILE_API_TOKEN, services.api);
  if (services.syncEngine !== undefined) kernel.registerService(MOBILE_SYNC_ENGINE_TOKEN, services.syncEngine);
  if (services.session !== undefined) kernel.registerService(MOBILE_SESSION_TOKEN, services.session);
  if (services.connection !== undefined) kernel.registerService(MOBILE_CONNECTION_TOKEN, services.connection);
  if (services.prefs !== undefined) kernel.registerService(MOBILE_PREFS_TOKEN, services.prefs);
  if (services.theme !== undefined) kernel.registerService(MOBILE_THEME_TOKEN, services.theme);
  if (services.push !== undefined) kernel.registerService(MOBILE_PUSH_TOKEN, services.push);
  if (services.health !== undefined) kernel.registerService(MOBILE_HEALTH_TOKEN, services.health);
  if (services.liveActivities !== undefined) kernel.registerService(MOBILE_LIVE_ACTIVITIES_TOKEN, services.liveActivities);

  if (services.hostHttp !== undefined) {
    kernel.registerService(HOST_HTTP_TOKEN, services.hostHttp);
  } else if (services.http !== undefined) {
    kernel.registerService(HOST_HTTP_TOKEN, createMobileHostHttp(services.http));
  } else if (services.api?.http !== undefined) {
    kernel.registerService(HOST_HTTP_TOKEN, createMobileHostHttp(services.api.http));
  }

  if (services.hostStorage !== undefined) {
    kernel.registerService(HOST_STORAGE_TOKEN, services.hostStorage);
  } else if (!kernel.hasService(HOST_STORAGE_TOKEN)) {
    kernel.registerService(HOST_STORAGE_TOKEN, createMemoryHostStorage());
  }

  if (services.hostUi !== undefined) {
    kernel.registerService(HOST_UI_TOKEN, services.hostUi);
  } else if (!kernel.hasService(HOST_UI_TOKEN)) {
    kernel.registerService(HOST_UI_TOKEN, createMobileHostUi());
  }

  if (services.messageBlocks !== undefined) {
    kernel.registerService(HOST_MESSAGE_BLOCKS_TOKEN, services.messageBlocks);
  } else if (!kernel.hasService(HOST_MESSAGE_BLOCKS_TOKEN)) {
    kernel.registerService(HOST_MESSAGE_BLOCKS_TOKEN, createMessageBlockRegistry());
  }

  if (services.hostNavigation !== undefined) {
    kernel.registerService(HOST_NAVIGATION_TOKEN, services.hostNavigation);
  }
}

/** Creates a mobile `ClientKernel` instance with fault-isolated logging and built-in plugins registered. */
export function createMobileKernel(options: CreateMobileKernelOptions = {}): ClientKernel {
  const kernel = createClientKernel({
    platform: "mobile",
    onPluginError: options.onPluginError ?? ((pluginId, event, error) => logError(`plugin:${pluginId}:${event.type}`, error)),
    onEventError: options.onEventError ?? ((pluginId, event, error) => logError(`plugin:${pluginId}:event:${event.topic}`, error)),
  });
  kernel.registerService(HOST_STORAGE_TOKEN, options.services?.hostStorage ?? createMemoryHostStorage());
  kernel.registerService(HOST_UI_TOKEN, options.services?.hostUi ?? createMobileHostUi());
  kernel.registerService(HOST_MESSAGE_BLOCKS_TOKEN, options.services?.messageBlocks ?? createMessageBlockRegistry());
  if (options.services) {
    bindMobileServices(kernel, options.services);
  }
  for (const plugin of options.plugins ?? BUILT_IN_MOBILE_PLUGINS) {
    kernel.registerPlugin(plugin);
  }
  if (options.plugins === undefined) {
    registerLazyMobileDeclarativeExtensions(kernel);
  }
  return kernel;
}

/** Shared mobile microkernel host instance used by the app shell and `<PluginSlot>`. */
export let mobileKernel: ClientKernel = createMobileKernel();

/** Resolves a message block renderer registered via `HOST_MESSAGE_BLOCKS_TOKEN` on the active Mobile kernel. */
export function resolveMobileKernelMessageBlockRenderer(kind: string): MessageBlockRenderer | undefined {
  return mobileKernel.getService(HOST_MESSAGE_BLOCKS_TOKEN)?.resolve(kind);
}

/** Binds mobile core services onto the shared `mobileKernel` instance and returns it. */
export function initMobileKernel(services: Partial<MobileServices>): ClientKernel {
  bindMobileServices(mobileKernel, services);
  return mobileKernel;
}

/** Dispatches a normalized lifecycle event to all enabled plugins on `mobileKernel`. */
export function dispatchMobileLifecycle(event: ClientLifecycleEvent): Promise<LifecycleDispatchResult> {
  return mobileKernel.dispatchLifecycle(event);
}

/** Replaces the shared `mobileKernel` with a fresh instance for deterministic test isolation. */
export function resetMobileKernelForTests(options: CreateMobileKernelOptions = {}): ClientKernel {
  mobileKernel = createMobileKernel(options);
  return mobileKernel;
}

/** Maps a mobile OS network link category and online bit onto the shared client-kernel enum. */
export function toClientNetworkLink(online: boolean, kind: NetworkLinkKind | null | undefined): ClientNetworkLinkKind {
  if (!online || kind === "none") return "offline";
  if (kind === "wifi" || kind === "cellular" || kind === "ethernet") return kind;
  return "unknown";
}

export interface MobileLifecycleObserverDeps {
  readonly sessionStore: Pick<StoreApi<SessionState>, "getState" | "subscribe">;
  readonly fallbackStore: Pick<StoreApi<FallbackState>, "getState" | "subscribe">;
  readonly connectionStore: Pick<StoreApi<ConnectionState>, "getState" | "subscribe">;
  readonly roomSyncStore: Pick<StoreApi<RoomSyncState>, "getState" | "subscribe">;
  readonly getActiveServerId: (session: SessionState, using: FallbackState["using"]) => string | null;
  readonly getNetworkKind: () => NetworkLinkKind | null | undefined;
  readonly dispatch?: (event: ClientLifecycleEvent) => Promise<LifecycleDispatchResult>;
  readonly onDispatchError?: (where: string, cause: unknown) => void;
  readonly kernel?: ClientKernel;
  readonly syncRuntimeExtensions?: boolean;
}

/**
 * Subscribes to existing mobile stores and forwards `sign_out`, `server_change`, and deduplicated
 * `network_change` events into the microkernel without coupling store factories to the plugin host.
 */
export function attachMobileLifecycleObservers(deps: MobileLifecycleObserverDeps): () => void {
  const kernel = deps.kernel ?? mobileKernel;
  const dispatch = deps.dispatch ?? dispatchMobileLifecycle;
  const reportError = deps.onDispatchError ?? logError;

  const emit = (event: ClientLifecycleEvent): void => {
    dispatch(event).catch((cause: unknown) => {
      reportError(`App: kernel ${event.type}`, cause);
    });
  };

  let activeRuntimeAbort: AbortController | null = null;
  let disposed = false;

  const abortRuntimeSync = (): void => {
    activeRuntimeAbort?.abort();
    activeRuntimeAbort = null;
  };

  const syncRuntimeForServer = (serverId: string | null): void => {
    if (disposed || deps.syncRuntimeExtensions === false) return;
    abortRuntimeSync();
    clearMobileRuntimeExtensions(kernel);
    if (!serverId) return;
    const http = kernel.getService(HOST_HTTP_TOKEN);
    if (!http) return;
    const controller = new AbortController();
    activeRuntimeAbort = controller;
    syncMobileRuntimeExtensions(kernel, http, { signal: controller.signal })
      .catch(() => {
        // Ignore servers that do not expose `/api/plugins/runtime` or transient offline errors.
      })
      .finally(() => {
        if (activeRuntimeAbort === controller) {
          activeRuntimeAbort = null;
        }
      });
  };

  let currentServerId = deps.getActiveServerId(deps.sessionStore.getState(), deps.fallbackStore.getState().using);
  let lastOnline = !isNoInternet(deps.connectionStore.getState());
  let lastLink = toClientNetworkLink(lastOnline, deps.getNetworkKind());

  if (currentServerId) {
    syncRuntimeForServer(currentServerId);
  }

  const checkNetwork = (): void => {
    const nextOnline = !isNoInternet(deps.connectionStore.getState());
    const nextLink = toClientNetworkLink(nextOnline, deps.getNetworkKind());
    if (nextOnline === lastOnline && nextLink === lastLink) return;
    lastOnline = nextOnline;
    lastLink = nextLink;
    emit({ type: "network_change", online: nextOnline, link: nextLink });
  };

  const unsubSession = deps.sessionStore.subscribe((now, before) => {
    const using = deps.fallbackStore.getState().using;
    const nextServerId = deps.getActiveServerId(now, using);
    if (before.status === "signedIn" && now.status === "signedOut") {
      const previousServerId = currentServerId ?? deps.getActiveServerId(before, using);
      currentServerId = nextServerId;
      syncRuntimeForServer(null);
      emit({ type: "sign_out", previousServerId });
      return;
    }
    if (nextServerId !== currentServerId) {
      const previousServerId = currentServerId;
      currentServerId = nextServerId;
      syncRuntimeForServer(nextServerId);
      emit({ type: "server_change", previousServerId, serverId: nextServerId });
    }
  });

  const unsubFallback = deps.fallbackStore.subscribe((now, before) => {
    if (now.using === before.using) return;
    const nextServerId = deps.getActiveServerId(deps.sessionStore.getState(), now.using);
    if (nextServerId === currentServerId) return;
    const previousServerId = currentServerId;
    currentServerId = nextServerId;
    syncRuntimeForServer(nextServerId);
    emit({ type: "server_change", previousServerId, serverId: nextServerId });
  });

  const unsubConnection = deps.connectionStore.subscribe(() => {
    checkNetwork();
  });

  // `networkMonitor.onNetworkChanged` bumps `reconnectSeq` on link handoffs (e.g. Wi-Fi <-> cellular)
  // even when `osOnline` stays true, so listening here captures interface changes too.
  const unsubRoomSync = deps.roomSyncStore.subscribe(() => {
    checkNetwork();
  });

  return () => {
    disposed = true;
    abortRuntimeSync();
    unsubSession();
    unsubFallback();
    unsubConnection();
    unsubRoomSync();
  };
}
