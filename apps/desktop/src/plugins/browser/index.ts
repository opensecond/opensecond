// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, HostHttpClient } from "@opensecond/client-kernel";
import {
  BROWSER_DESKTOP_ACTIVATION_EVENTS,
  BROWSER_DESKTOP_ROUTES,
  BROWSER_DESKTOP_ROUTE_IDS,
  BROWSER_PAGE_ROUTE_ID,
  BROWSER_PLUGIN_ID,
  createBrowserDesktopManifest,
  type BrowserDesktopRouteId,
} from "@opensecond/ext-browser/manifest";
import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

export {
  BROWSER_DESKTOP_ACTIVATION_EVENTS,
  BROWSER_DESKTOP_ROUTES,
  BROWSER_DESKTOP_ROUTE_IDS,
  BROWSER_PAGE_ROUTE_ID,
  BROWSER_PLUGIN_ID,
  createBrowserDesktopManifest,
  type BrowserDesktopRouteId,
};

const BROWSER_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(BROWSER_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Browser plugin is registered and currently enabled on the active Desktop kernel. */
export function isBrowserPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(BROWSER_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Browser plugin. */
export function isBrowserExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && BROWSER_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Browser extension route only when the Browser plugin is enabled; returns whether navigation occurred. */
export function navigateToBrowserRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: BrowserDesktopRouteId = BROWSER_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isBrowserPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}

/**
 * Registers `@opensecond/ext-browser` lazily on `kernel`.
 * `@opensecond/ext-browser/plugin` and `DesktopBrowserPage` are ONLY fetched via dynamic import when activated.
 */
export function registerBrowserDesktopPlugin(kernel: ClientKernel, getHttp: () => HostHttpClient | undefined): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === BROWSER_PLUGIN_ID)) {
    return false;
  }
  const manifest = createBrowserDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createBrowserExtension } = await import("@opensecond/ext-browser/plugin");
    return createBrowserExtension({
      manifest,
      getHttp,
      routeLoaders: {
        [BROWSER_PAGE_ROUTE_ID]: () => import("./DesktopBrowserPage.tsx"),
      },
    });
  });
}
