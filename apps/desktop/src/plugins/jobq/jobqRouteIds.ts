// License: PolyForm-Noncommercial-1.0.0

import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical identifier for the Distributed Job Queue client extension. */
export const JOBQ_PLUGIN_ID = "jobq" as const;

/** Canonical route identifier for the Desktop Job Queue board (`"jobq.board"`). */
export const JOBQ_PAGE_ROUTE_ID = "jobq.board" as const;

/** Canonical route identifiers for Desktop surfaces owned by the Job Queue extension. */
export const JOBQ_DESKTOP_ROUTE_IDS = {
  board: JOBQ_PAGE_ROUTE_ID,
} as const;

export type JobqDesktopRouteId = (typeof JOBQ_DESKTOP_ROUTE_IDS)[keyof typeof JOBQ_DESKTOP_ROUTE_IDS];

const JOBQ_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(JOBQ_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Job Queue plugin is registered and currently enabled on the active Desktop kernel. */
export function isJobqPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(JOBQ_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Job Queue plugin. */
export function isJobqExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && JOBQ_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to the Job Queue board only when the plugin is enabled; returns whether navigation occurred. */
export function navigateToJobqRoute(navigate: (route: DesktopRoute) => void, routeId: JobqDesktopRouteId = JOBQ_PAGE_ROUTE_ID): boolean {
  if (!isJobqPluginEnabled()) return false;
  navigate({ kind: "extension", routeId });
  return true;
}
