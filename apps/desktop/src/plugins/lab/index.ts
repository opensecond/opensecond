// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel } from "@opensecond/client-kernel";
import {
  LAB_DESKTOP_ACTIVATION_EVENTS,
  LAB_DESKTOP_ROUTES,
  LAB_DESKTOP_ROUTE_IDS,
  LAB_PAGE_ROUTE_ID,
  LAB_PLUGIN_ID,
  createLabDesktopManifest,
  type LabDesktopRouteId,
} from "@opensecond/ext-lab/manifest";
import { isLabExtensionRoute, isLabPluginEnabled, navigateToLabRoute } from "./labRouteIds.ts";

export {
  LAB_DESKTOP_ACTIVATION_EVENTS,
  LAB_DESKTOP_ROUTES,
  LAB_DESKTOP_ROUTE_IDS,
  LAB_PAGE_ROUTE_ID,
  LAB_PLUGIN_ID,
  createLabDesktopManifest,
  isLabExtensionRoute,
  isLabPluginEnabled,
  navigateToLabRoute,
  type LabDesktopRouteId,
};

/**
 * Registers `@opensecond/ext-lab` lazily on `kernel`.
 * `@opensecond/ext-lab/plugin` and `DesktopLabPage` are ONLY fetched via dynamic import when activated.
 */
export function registerLabDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === LAB_PLUGIN_ID)) {
    return false;
  }
  const manifest = createLabDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createLabExtension } = await import("@opensecond/ext-lab/plugin");
    return createLabExtension({
      manifest,
      routeLoaders: {
        [LAB_PAGE_ROUTE_ID]: () => import("./DesktopLabPage.tsx"),
      },
    });
  });
}
