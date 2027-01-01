// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel } from "@opensecond/client-kernel";
import {
  CALENDAR_DESKTOP_ACTIVATION_EVENTS,
  CALENDAR_DESKTOP_ROUTES,
  CALENDAR_DESKTOP_ROUTE_IDS,
  CALENDAR_PAGE_ROUTE_ID,
  CALENDAR_PLUGIN_ID,
  createCalendarDesktopManifest,
  type CalendarDesktopRouteId,
} from "@opensecond/ext-calendar/manifest";
import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

export {
  CALENDAR_DESKTOP_ACTIVATION_EVENTS,
  CALENDAR_DESKTOP_ROUTES,
  CALENDAR_DESKTOP_ROUTE_IDS,
  CALENDAR_PAGE_ROUTE_ID,
  CALENDAR_PLUGIN_ID,
  createCalendarDesktopManifest,
  type CalendarDesktopRouteId,
};

const CALENDAR_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(CALENDAR_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Calendar plugin is registered and currently enabled on the active Desktop kernel. */
export function isCalendarPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(CALENDAR_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Calendar plugin. */
export function isCalendarExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && CALENDAR_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Calendar extension route only when the Calendar plugin is enabled; returns whether navigation occurred. */
export function navigateToCalendarRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: CalendarDesktopRouteId = CALENDAR_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isCalendarPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}

/**
 * Registers `@opensecond/ext-calendar` lazily on `kernel`.
 * `@opensecond/ext-calendar/plugin` and `DesktopCalendarPage` are ONLY fetched via dynamic import when activated.
 */
export function registerCalendarDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === CALENDAR_PLUGIN_ID)) {
    return false;
  }
  const manifest = createCalendarDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createCalendarExtension } = await import("@opensecond/ext-calendar/plugin");
    return createCalendarExtension({
      manifest,
      routeLoaders: {
        [CALENDAR_PAGE_ROUTE_ID]: () => import("./DesktopCalendarPage.tsx"),
      },
    });
  });
}
