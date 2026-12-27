import {
  HOST_HTTP_TOKEN,
  type ClientPlugin,
  type ClientPluginContext,
  type ClientPluginHooks,
  type ClientPluginManifest,
} from "@opensecond/client-kernel";
import type { HostHttpClient } from "@opensecond/client-kernel/host";
import { FOCUS_PLUGIN_ID, FOCUS_ROUTE_ID, FOCUS_WORK_STRIP_CONTRIBUTION_POINT, createFocusManifest } from "./manifest";
import { extractEventRoomId } from "./model";
import { createFocusRoomStore, type RoomFocusStateProvider } from "./store";

/** Contribution identifier used when registering the Focus room store on `work_strip.room_focus`. */
export const FOCUS_ROOM_STORE_CONTRIBUTION_ID = "room-focus-store";

/** Lazy UI slot binding supplied by a host shell to [`createFocusExtension`]. */
export interface FocusExtensionSlotRegistration<TComponent = unknown> {
  readonly slotId: string;
  readonly loader: () => Promise<{ default: TComponent }>;
}

/** Command handler binding supplied by a host shell to [`createFocusExtension`]. */
export interface FocusExtensionCommandRegistration {
  readonly id: string;
  readonly handler: (context?: Readonly<Record<string, unknown>>) => void | Promise<void>;
}

/** Shell-specific adapters injected when creating the Focus client extension. */
export interface FocusExtensionAdapters<TSlot = unknown, TRoute = unknown> {
  readonly manifest?: Partial<ClientPluginManifest>;
  readonly store?: RoomFocusStateProvider;
  readonly getHttp?: (ctx: ClientPluginContext) => HostHttpClient | undefined;
  readonly preview?: () => boolean;
  readonly slots?: readonly FocusExtensionSlotRegistration<TSlot>[];
  readonly routeLoader?: () => Promise<{ default: TRoute }>;
  readonly commands?: readonly FocusExtensionCommandRegistration[];
  readonly onForeground?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onServerChange?: (ctx: ClientPluginContext) => void | Promise<void>;
  readonly onSignOut?: (ctx: ClientPluginContext) => void | Promise<void>;
}

/** Instantiates the framework-neutral Focus [`ClientPlugin`] ready for registration on a [`ClientKernel`]. */
export function createFocusExtension<TSlot = unknown, TRoute = unknown>(
  adapters: FocusExtensionAdapters<TSlot, TRoute> = {},
): ClientPlugin {
  const manifest = createFocusManifest(adapters.manifest);
  let activeStore: RoomFocusStateProvider | undefined;
  let ownsStore = false;

  const hooks: ClientPluginHooks = {
    ...(adapters.onForeground ? { onForeground: (ctx: ClientPluginContext) => adapters.onForeground?.(ctx) } : {}),
    async onServerChange(ctx) {
      activeStore?.reset();
      await adapters.onServerChange?.(ctx);
    },
    async onSignOut(ctx) {
      activeStore?.reset();
      await adapters.onSignOut?.(ctx);
    },
  };

  return {
    manifest,
    hooks,
    setup(ctx) {
      const getHttp = adapters.getHttp ?? ((context: ClientPluginContext) => context.getService(HOST_HTTP_TOKEN));
      const store =
        adapters.store ?? createFocusRoomStore(() => getHttp(ctx), adapters.preview ? { preview: adapters.preview } : undefined);
      activeStore = store;
      ownsStore = adapters.store === undefined;

      ctx.addDisposable(() => {
        if (ownsStore) {
          store.reset();
        }
        activeStore = undefined;
        ownsStore = false;
      });

      ctx.addDisposable(ctx.registerContribution(FOCUS_WORK_STRIP_CONTRIBUTION_POINT, FOCUS_ROOM_STORE_CONTRIBUTION_ID, store, 100));

      if (manifest.capabilities.includes("events")) {
        ctx.addDisposable(
          ctx.onEvent({ pluginId: FOCUS_PLUGIN_ID }, (event) => {
            const roomId = extractEventRoomId(event);
            if (roomId !== undefined) {
              store.refreshRoom(roomId).catch(() => undefined);
              return;
            }
            if (store.refreshAllLoaded) {
              store.refreshAllLoaded().catch(() => undefined);
              return;
            }
            if (store.getLoadedRoomIds) {
              for (const loadedRoomId of store.getLoadedRoomIds()) {
                store.refreshRoom(loadedRoomId).catch(() => undefined);
              }
            }
          }),
        );
      }

      for (const slot of adapters.slots ?? []) {
        ctx.registerSlot(slot.slotId, slot.loader);
        ctx.addDisposable(() => {
          ctx.unregisterSlot(slot.slotId);
        });
      }

      if (adapters.routeLoader && manifest.routes?.some((route) => route.routeId === FOCUS_ROUTE_ID)) {
        ctx.addDisposable(ctx.registerRoute(FOCUS_ROUTE_ID, adapters.routeLoader));
      }

      for (const command of adapters.commands ?? []) {
        ctx.addDisposable(ctx.registerCommand(command.id, command.handler));
      }
    },
    dispose() {
      activeStore = undefined;
      ownsStore = false;
    },
  };
}
