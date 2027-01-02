// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, ClientPluginManifest } from "@opensecond/client-kernel";
import {
  PROACTIVE_DESKTOP_ACTIVATION_EVENTS,
  PROACTIVE_DESKTOP_ROUTES,
  PROACTIVE_DESKTOP_ROUTE_IDS,
  PROACTIVE_PAGE_ROUTE_ID,
  PROACTIVE_PLUGIN_ID,
  createProactiveDesktopManifest,
  type ProactiveDesktopRouteId,
} from "@opensecond/ext-proactive/manifest";

export {
  PROACTIVE_DESKTOP_ACTIVATION_EVENTS,
  PROACTIVE_DESKTOP_ROUTES,
  PROACTIVE_DESKTOP_ROUTE_IDS,
  PROACTIVE_PAGE_ROUTE_ID,
  PROACTIVE_PLUGIN_ID,
  createProactiveDesktopManifest,
  type ProactiveDesktopRouteId,
};

/**
 * Registers `@opensecond/ext-proactive` lazily on `kernel` with `serverManaged: true` and `defaultEnabled: false`.
 * `@opensecond/ext-proactive/plugin` and `@opensecond/ext-proactive/desktop` are ONLY fetched via dynamic import
 * once the `proactive` plugin is enabled and activated — adding 0 bytes to the Minimal Core entry chunk.
 */
export function registerProactiveDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === PROACTIVE_PLUGIN_ID)) {
    return false;
  }
  const manifest: ClientPluginManifest = createProactiveDesktopManifest({
    platforms: ["desktop"],
    serverManaged: true,
    defaultEnabled: false,
  });
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createProactiveExtension } = await import("@opensecond/ext-proactive/plugin");
    return createProactiveExtension({
      manifest,
      routeLoaders: {
        [PROACTIVE_PAGE_ROUTE_ID]: async () => {
          const { ProactiveDesktopPanel } = await import("@opensecond/ext-proactive/desktop");
          return { default: ProactiveDesktopPanel };
        },
      },
    });
  });
}
