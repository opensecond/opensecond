import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import { BROWSER_PLUGIN_ID, BROWSER_ROUTE_ID, createBrowserManifest } from "./manifest";
import { extractBrowserEventDevice } from "./model";
import { createBrowserSessionStore, type BrowserSessionStore } from "./store";

/** Lazy UI slot loader contributed by a host shell to the Browser extension. */
export interface BrowserExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Platform-specific adapters injected when constructing the Browser [`ClientPlugin`]. */
export interface BrowserExtensionAdapters<TSlot = unknown, TRoute = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: BrowserSessionStore;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly getDevice?: (ctx: ClientPluginContext) => string | undefined;
  readonly slots?: readonly BrowserExtensionSlotRegistration<TSlot>[];
  readonly routeLoader?: () => Promise<{ default: TRoute }>;
  readonly onBoot?: ClientPluginHooks["onBoot"];
  readonly onForeground?: ClientPluginHooks["onForeground"];
  readonly onBackground?: ClientPluginHooks["onBackground"];
  readonly onNetworkChange?: ClientPluginHooks["onNetworkChange"];
  readonly onServerChange?: ClientPluginHooks["onServerChange"];
  readonly onSignOut?: ClientPluginHooks["onSignOut"];
}

/** Creates the framework-neutral Browser extension wired to host adapters and live event refreshes. */
export function createBrowserExtension<TSlot = unknown, TRoute = unknown>(
  adapters?: BrowserExtensionAdapters<TSlot, TRoute>,
): ClientPlugin {
  const manifest = createBrowserManifest(adapters?.manifest);
  const store = adapters?.store ?? createBrowserSessionStore();
  const ownsStore = adapters?.store === undefined;
  const resolveHttp = (ctx: ClientPluginContext): HostHttpClient | undefined =>
    adapters?.getHttp ? adapters.getHttp(ctx) : ctx.getService(HOST_HTTP_TOKEN);

  const onBoot = adapters?.onBoot;
  const onForeground = adapters?.onForeground;
  const onBackground = adapters?.onBackground;
  const onNetworkChange = adapters?.onNetworkChange;
  const onServerChange = adapters?.onServerChange;
  const onSignOut = adapters?.onSignOut;

  const hooks: ClientPluginHooks = {
    ...(onBoot ? { onBoot: (ctx, event) => onBoot(ctx, event) } : {}),
    ...(onForeground ? { onForeground: (ctx) => onForeground(ctx) } : {}),
    ...(onBackground ? { onBackground: (ctx) => onBackground(ctx) } : {}),
    ...(onNetworkChange ? { onNetworkChange: (ctx, event) => onNetworkChange(ctx, event) } : {}),
    onServerChange(ctx, event) {
      store.reset();
      return onServerChange?.(ctx, event);
    },
    onSignOut(ctx, event) {
      store.reset();
      return onSignOut?.(ctx, event);
    },
  };

  return {
    manifest,
    hooks,
    setup(ctx) {
      if (ownsStore) {
        ctx.addDisposable(() => {
          store.reset();
        });
      }
      if (manifest.capabilities.includes("events")) {
        const sub = ctx.onEvent({ pluginId: BROWSER_PLUGIN_ID }, (event) => {
          const http = resolveHttp(ctx);
          if (!http) return;
          const eventDevice = extractBrowserEventDevice(event);
          if (eventDevice !== undefined) {
            store.refresh(eventDevice, http).catch(() => undefined);
            return;
          }
          if (store.getLoadedDevices().length > 0) {
            store.refreshAllLoaded(http).catch(() => undefined);
            return;
          }
          const defaultDevice = adapters?.getDevice?.(ctx)?.trim();
          if (defaultDevice) {
            store.refresh(defaultDevice, http).catch(() => undefined);
          }
        });
        ctx.addDisposable(sub);
      }
      for (const slot of adapters?.slots ?? []) {
        ctx.registerSlot(slot.slotId, slot.loader);
        ctx.addDisposable(() => {
          ctx.unregisterSlot(slot.slotId);
        });
      }
      if (adapters?.routeLoader && manifest.routes?.some((route) => route.routeId === BROWSER_ROUTE_ID)) {
        ctx.addDisposable(ctx.registerRoute(BROWSER_ROUTE_ID, adapters.routeLoader));
      }
    },
  };
}
