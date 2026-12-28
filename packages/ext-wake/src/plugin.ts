import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import { WAKE_PLUGIN_ID, createWakeManifest } from "./manifest";
import { createWakeSummaryStore, type WakeSummaryStore } from "./store";

/** Lazy UI slot loader contributed by a host shell to the Wake extension. */
export interface WakeExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Platform-specific adapters injected when constructing the Wake [`ClientPlugin`]. */
export interface WakeExtensionAdapters<TSlot = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: WakeSummaryStore;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly slots?: readonly WakeExtensionSlotRegistration<TSlot>[];
  readonly onBoot?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onForeground?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onServerChange?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onSignOut?: (ctx: ClientPluginContext) => void | Promise<void>;
}

/** Creates the framework-neutral Wake extension wired to host adapters and live event refreshes. */
export function createWakeExtension<TSlot = unknown>(adapters?: WakeExtensionAdapters<TSlot>): ClientPlugin {
  const manifest = createWakeManifest(adapters?.manifest);
  const store = adapters?.store ?? createWakeSummaryStore();
  const resolveHttp = (ctx: ClientPluginContext): HostHttpClient | undefined =>
    adapters?.getHttp ? adapters.getHttp(ctx) : ctx.getService(HOST_HTTP_TOKEN);

  const onBoot = adapters?.onBoot;
  const onForeground = adapters?.onForeground;
  const onServerChange = adapters?.onServerChange;
  const onSignOut = adapters?.onSignOut;

  const hooks: ClientPluginHooks = {
    ...(onBoot ? { onBoot: (ctx) => onBoot(ctx) } : {}),
    ...(onForeground ? { onForeground: (ctx) => onForeground(ctx) } : {}),
    onServerChange(ctx) {
      store.reset();
      return onServerChange?.(ctx);
    },
    onSignOut(ctx) {
      store.reset();
      return onSignOut?.(ctx);
    },
  };

  return {
    manifest,
    hooks,
    setup(ctx) {
      if (manifest.capabilities.includes("events")) {
        const sub = ctx.onEvent({ pluginId: WAKE_PLUGIN_ID }, () => {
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
    },
  };
}
