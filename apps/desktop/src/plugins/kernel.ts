import {
  createClientKernel,
  createServiceToken,
  type ClientKernel,
  type ClientLifecycleEvent,
  type ClientNetworkLinkKind,
  type ClientPlugin,
  type LifecycleDispatchResult,
} from "@opensecond/client-kernel";
import type { ClientPerfBuffer } from "@opensecond/client-kernel/perf";
import type { StoreApi } from "zustand/vanilla";
import { desktopPerf } from "@/state/clientPerf.ts";
import type { ConnectionMode, WorkspaceState } from "@/state/workspaceStore/types.ts";

/** Typed kernel service token exposing the active Desktop workspace store. */
export const DESKTOP_STORE_TOKEN = createServiceToken<StoreApi<WorkspaceState>>("desktop.workspaceStore");

/** Typed kernel service token exposing the passive Desktop performance buffer. */
export const DESKTOP_PERF_TOKEN = createServiceToken<ClientPerfBuffer>("desktop.perf");

export interface DesktopServices {
  readonly store?: StoreApi<WorkspaceState>;
  readonly perf?: ClientPerfBuffer;
}

export interface CreateDesktopKernelOptions {
  readonly services?: Partial<DesktopServices>;
  readonly plugins?: readonly ClientPlugin[];
  readonly onPluginError?: (pluginId: string, event: ClientLifecycleEvent, error: unknown) => void;
}

/** Creates a Desktop `ClientKernel` instance with fault-isolated error accounting and typed service tokens. */
export function createDesktopKernel(options: CreateDesktopKernelOptions = {}): ClientKernel {
  const perf = options.services?.perf ?? desktopPerf;
  const kernel = createClientKernel({
    platform: "desktop",
    onPluginError:
      options.onPluginError ??
      (() => {
        perf.incrementCounter("plugin_error");
      }),
  });
  kernel.registerService(DESKTOP_PERF_TOKEN, perf);
  if (options.services?.store !== undefined) {
    kernel.registerService(DESKTOP_STORE_TOKEN, options.services.store);
  }
  for (const plugin of options.plugins ?? []) {
    kernel.registerPlugin(plugin);
  }
  return kernel;
}

/** Shared Desktop microkernel host instance bound by `WorkspaceShell`. */
export let desktopKernel: ClientKernel = createDesktopKernel();

/** Dispatches a normalized lifecycle event to all enabled plugins on `desktopKernel`. */
export function dispatchDesktopLifecycle(event: ClientLifecycleEvent): Promise<LifecycleDispatchResult> {
  return desktopKernel.dispatchLifecycle(event);
}

/** Replaces the shared `desktopKernel` with a fresh instance for deterministic test isolation. */
export function resetDesktopKernelForTests(options: CreateDesktopKernelOptions = {}): ClientKernel {
  desktopKernel = createDesktopKernel(options);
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
 * Binds Desktop workspace store transitions and DOM visibility/focus/online events to
 * normalized `ClientLifecycleEvent` dispatches on the client microkernel.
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

  const emit = (event: ClientLifecycleEvent): void => {
    dispatch(event).catch((cause: unknown) => {
      options.onDispatchError?.(event.type, cause);
    });
  };

  const readNetwork = (state: WorkspaceState, forceOffline = false): { online: boolean; link: ClientNetworkLinkKind } => {
    const online = !forceOffline && getNavigatorOnline() && state.connectionMode !== "no_internet" && state.connectionMode !== "offline";
    const rawKind = state.connectionMode === "no_internet" || state.connectionMode === "offline" ? state.connectionMode : getNetworkKind();
    return { online, link: toDesktopNetworkLink(online, rawKind) };
  };

  const initial = store.getState();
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
    unsubStore();
    win?.removeEventListener("online", onOnline);
    win?.removeEventListener("offline", onOffline);
    win?.removeEventListener("focus", onFocus);
    win?.removeEventListener("blur", onBlur);
    doc?.removeEventListener("visibilitychange", onVisibilityChange);
  };
}
