import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
  type HostHttpClient,
} from "@opensecond/client-kernel";
import { HEALTH_PLUGIN_ID, createHealthManifest } from "./manifest";
import { createHealthSummaryStore, type HealthSummaryStore } from "./store";

/** Lazy UI slot loader contributed by a host shell to the Health extension. */
export interface HealthExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Platform-specific adapters injected when constructing the Health [`ClientPlugin`]. */
export interface HealthExtensionAdapters<TSlot = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: HealthSummaryStore;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly slots?: readonly HealthExtensionSlotRegistration<TSlot>[];
  readonly onBoot?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onForeground?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onServerChange?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onSignOut?: (ctx: ClientPluginContext) => void | Promise<void>;
}

/** Creates the framework-neutral Health extension wired to host adapters and live event refreshes. */
export function createHealthExtension<TSlot = unknown>(adapters?: HealthExtensionAdapters<TSlot>): ClientPlugin {
  const manifest = createHealthManifest(adapters?.manifest);
  const store = adapters?.store ?? createHealthSummaryStore();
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
        const sub = ctx.onEvent({ pluginId: HEALTH_PLUGIN_ID }, () => {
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
