import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import { CLOUD_VM_PLUGIN_ID, LIVE_SCREEN_ROUTE_ID, createCloudVmManifest } from "./manifest";
import { createCloudVmStore, type CloudVmStore } from "./store";

/** Lazy UI slot loader contributed by a host shell to the Cloud VM extension. */
export interface CloudVmExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Platform-specific adapters injected when constructing the Cloud VM [`ClientPlugin`]. */
export interface CloudVmExtensionAdapters<TSlot = unknown, TRoute = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: CloudVmStore;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly slots?: readonly CloudVmExtensionSlotRegistration<TSlot>[];
  readonly routeLoader?: () => Promise<{ default: TRoute }>;
  readonly onBoot?: ClientPluginHooks["onBoot"];
  readonly onForeground?: ClientPluginHooks["onForeground"];
  readonly onBackground?: ClientPluginHooks["onBackground"];
  readonly onNetworkChange?: ClientPluginHooks["onNetworkChange"];
  readonly onServerChange?: ClientPluginHooks["onServerChange"];
  readonly onSignOut?: ClientPluginHooks["onSignOut"];
}

/** Creates the framework-neutral Cloud VM extension wired to host adapters and live event refreshes. */
export function createCloudVmExtension<TSlot = unknown, TRoute = unknown>(
  adapters?: CloudVmExtensionAdapters<TSlot, TRoute>,
): ClientPlugin {
  const manifest = createCloudVmManifest(adapters?.manifest);
  const store = adapters?.store ?? createCloudVmStore();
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
        const sub = ctx.onEvent({ pluginId: CLOUD_VM_PLUGIN_ID }, () => {
          const http = resolveHttp(ctx);
          if (http) {
            store.refresh(http).catch(() => undefined);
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
      if (adapters?.routeLoader && manifest.routes?.some((route) => route.routeId === LIVE_SCREEN_ROUTE_ID)) {
        ctx.addDisposable(ctx.registerRoute(LIVE_SCREEN_ROUTE_ID, adapters.routeLoader));
      }
    },
  };
}
