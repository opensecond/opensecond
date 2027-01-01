// License: PolyForm-Noncommercial-1.0.0

import type { ComponentType } from "react";
import type { ClientKernel, HostHttpClient } from "@opensecond/client-kernel";
import {
  MEMORY_DESKTOP_ACTIVATION_EVENTS,
  MEMORY_DESKTOP_ROUTES,
  MEMORY_DESKTOP_ROUTE_IDS,
  MEMORY_DESKTOP_UI_SLOTS,
  MEMORY_PAGE_ROUTE_ID,
  MEMORY_PLUGIN_ID,
  createMemoryDesktopManifest,
  type MemoryDesktopRouteId,
} from "@opensecond/ext-memory/manifest";
import type { MemoryExtensionSlotRegistration } from "@opensecond/ext-memory/plugin";
import type { PluginSlotComponentProps } from "@/plugins/registry.ts";
import { isMemoryExtensionRoute, isMemoryPluginEnabled, navigateToMemoryRoute } from "./memoryRouteIds.ts";
import { desktopMemorySummaryStore } from "./memorySummaryCache.ts";

export {
  MEMORY_DESKTOP_ACTIVATION_EVENTS,
  MEMORY_DESKTOP_ROUTES,
  MEMORY_DESKTOP_ROUTE_IDS,
  MEMORY_DESKTOP_UI_SLOTS,
  MEMORY_PAGE_ROUTE_ID,
  MEMORY_PLUGIN_ID,
  createMemoryDesktopManifest,
  isMemoryExtensionRoute,
  isMemoryPluginEnabled,
  navigateToMemoryRoute,
  type MemoryDesktopRouteId,
};

type DesktopSlotComponent = ComponentType<PluginSlotComponentProps>;

/**
 * Registers `@opensecond/ext-memory` lazily on `kernel`.
 * `@opensecond/ext-memory/plugin` and `DesktopMemoryPage` are ONLY fetched via dynamic import when activated.
 */
export function registerMemoryDesktopPlugin(
  kernel: ClientKernel,
  getHttp: () => HostHttpClient | undefined,
  slots: () => readonly MemoryExtensionSlotRegistration<DesktopSlotComponent>[],
): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === MEMORY_PLUGIN_ID)) {
    return false;
  }
  const manifest = createMemoryDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createMemoryExtension } = await import("@opensecond/ext-memory/plugin");
    return createMemoryExtension<DesktopSlotComponent>({
      manifest,
      store: desktopMemorySummaryStore,
      getHttp,
      slots: slots(),
      routeLoaders: {
        [MEMORY_PAGE_ROUTE_ID]: () => import("./DesktopMemoryPage.tsx"),
      },
    });
  });
}
