// License: PolyForm-Noncommercial-1.0.0

import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical identifier for the Memory client extension. */
export const MEMORY_PLUGIN_ID = "memory" as const;

/** Canonical route identifier for the Desktop Memory page (`"memory.page"`). */
export const MEMORY_PAGE_ROUTE_ID = "memory.page" as const;

/** Canonical route identifiers for Desktop surfaces owned by the Memory extension. */
export const MEMORY_DESKTOP_ROUTE_IDS = {
  page: MEMORY_PAGE_ROUTE_ID,
} as const;

export type MemoryDesktopRouteId = (typeof MEMORY_DESKTOP_ROUTE_IDS)[keyof typeof MEMORY_DESKTOP_ROUTE_IDS];

const MEMORY_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(MEMORY_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Memory plugin is registered and currently enabled on the active Desktop kernel. */
export function isMemoryPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(MEMORY_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Memory plugin. */
export function isMemoryExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && MEMORY_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to a Memory extension route only when the Memory plugin is enabled; returns whether navigation occurred. */
export function navigateToMemoryRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: MemoryDesktopRouteId = MEMORY_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isMemoryPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}
