// License: PolyForm-Noncommercial-1.0.0

import type { DesktopRoute } from "@/app/routes.ts";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

/** Canonical identifier for the Onboarding client extension. */
export const ONBOARDING_PLUGIN_ID = "onboarding" as const;

/** Canonical route identifier for the Desktop Setup Wizard page (`"onboarding.page"`). */
export const ONBOARDING_PAGE_ROUTE_ID = "onboarding.page" as const;

/** Canonical route identifiers for Desktop surfaces owned by the Onboarding extension. */
export const ONBOARDING_DESKTOP_ROUTE_IDS = {
  page: ONBOARDING_PAGE_ROUTE_ID,
} as const;

export type OnboardingDesktopRouteId = (typeof ONBOARDING_DESKTOP_ROUTE_IDS)[keyof typeof ONBOARDING_DESKTOP_ROUTE_IDS];

const ONBOARDING_ROUTE_ID_SET: ReadonlySet<string> = new Set(Object.values(ONBOARDING_DESKTOP_ROUTE_IDS));

/** Returns `true` when the Onboarding plugin is registered and currently enabled on the active Desktop kernel. */
export function isOnboardingPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(ONBOARDING_PLUGIN_ID) ?? false;
}

/** Returns `true` when `route` is an extension route owned by the Onboarding plugin. */
export function isOnboardingExtensionRoute(route: DesktopRoute): boolean {
  return route.kind === "extension" && ONBOARDING_ROUTE_ID_SET.has(route.routeId);
}

/** Navigates to an Onboarding extension route only when the Onboarding plugin is enabled; returns whether navigation occurred. */
export function navigateToOnboardingRoute(
  navigate: (route: DesktopRoute) => void,
  routeId: OnboardingDesktopRouteId = ONBOARDING_PAGE_ROUTE_ID,
  params?: Record<string, string>,
): boolean {
  if (!isOnboardingPluginEnabled()) return false;
  navigate({
    kind: "extension",
    routeId,
    ...(params && Object.keys(params).length > 0 ? { params } : {}),
  });
  return true;
}
