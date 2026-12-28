import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import { DIARY_PLUGIN_ID, DIARY_ROUTE_ID, QUICK_NOTE_ROUTE_ID, createDiaryManifest } from "./manifest";
import { createDiaryNotesStore, type DiaryNotesStore } from "./store";

/** Lazy UI slot loader contributed by a host shell to the Diary extension. */
export interface DiaryExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Optional lazy route loaders contributed by a host shell to the Diary extension. */
export interface DiaryExtensionRouteLoaders<TRoute = unknown> {
  readonly [DIARY_ROUTE_ID]?: () => Promise<{ default: TRoute }>;
  readonly [QUICK_NOTE_ROUTE_ID]?: () => Promise<{ default: TRoute }>;
}

/** Platform-specific adapters injected when constructing the Diary [`ClientPlugin`]. */
export interface DiaryExtensionAdapters<TSlot = unknown, TRoute = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: DiaryNotesStore;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly slots?: readonly DiaryExtensionSlotRegistration<TSlot>[];
  readonly routeLoaders?: DiaryExtensionRouteLoaders<TRoute>;
  readonly onBoot?: ClientPluginHooks["onBoot"];
  readonly onForeground?: ClientPluginHooks["onForeground"];
  readonly onBackground?: ClientPluginHooks["onBackground"];
  readonly onNetworkChange?: ClientPluginHooks["onNetworkChange"];
  readonly onServerChange?: ClientPluginHooks["onServerChange"];
  readonly onSignOut?: ClientPluginHooks["onSignOut"];
}

/** Creates the framework-neutral Diary extension wired to host adapters and live event refreshes. */
export function createDiaryExtension<TSlot = unknown, TRoute = unknown>(adapters?: DiaryExtensionAdapters<TSlot, TRoute>): ClientPlugin {
  const manifest = createDiaryManifest(adapters?.manifest);
  const store = adapters?.store ?? createDiaryNotesStore();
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
        const sub = ctx.onEvent({ pluginId: DIARY_PLUGIN_ID }, () => {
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
      const routeEntries: readonly (readonly [string, (() => Promise<{ default: TRoute }>) | undefined])[] = [
        [DIARY_ROUTE_ID, adapters?.routeLoaders?.[DIARY_ROUTE_ID]],
        [QUICK_NOTE_ROUTE_ID, adapters?.routeLoaders?.[QUICK_NOTE_ROUTE_ID]],
      ];
      for (const [routeId, loader] of routeEntries) {
        if (loader && manifest.routes?.some((route) => route.routeId === routeId)) {
          ctx.addDisposable(ctx.registerRoute(routeId, loader));
        }
      }
    },
  };
}
