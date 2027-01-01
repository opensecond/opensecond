// License: PolyForm-Noncommercial-1.0.0

import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical identifier for the Lab client extension. */
export const LAB_PLUGIN_ID = "lab" as const;

/** Canonical route identifier for the Desktop Lab page (`"lab.page"`). */
export const LAB_PAGE_ROUTE_ID = "lab.page" as const;

/** Canonical route identifiers for Desktop surfaces owned by the Lab extension. */
export const LAB_DESKTOP_ROUTE_IDS = {
  page: LAB_PAGE_ROUTE_ID,
} as const;

export type LabDesktopRouteId = (typeof LAB_DESKTOP_ROUTE_IDS)[keyof typeof LAB_DESKTOP_ROUTE_IDS];

const LAB_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(LAB_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Lab plugin is registered and currently enabled on the active Desktop kernel. */
export function isLabPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(LAB_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Lab plugin. */
export function isLabExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && LAB_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Lab extension route only when the Lab plugin is enabled; returns whether navigation occurred. */
export function navigateToLabRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: LabDesktopRouteId = LAB_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isLabPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}
