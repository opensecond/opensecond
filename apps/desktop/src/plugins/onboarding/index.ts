// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, HostHttpClient } from "@opensecond/client-kernel";
import {
  ONBOARDING_DESKTOP_ACTIVATION_EVENTS,
  ONBOARDING_DESKTOP_ROUTES,
  ONBOARDING_DESKTOP_ROUTE_IDS,
  ONBOARDING_PAGE_ROUTE_ID,
  ONBOARDING_PLUGIN_ID,
  createOnboardingDesktopManifest,
  type OnboardingDesktopRouteId,
} from "@opensecond/ext-onboarding/manifest";
import { isOnboardingExtensionRoute, isOnboardingPluginEnabled, navigateToOnboardingRoute } from "./onboardingRouteIds.ts";

export {
  ONBOARDING_DESKTOP_ACTIVATION_EVENTS,
  ONBOARDING_DESKTOP_ROUTES,
  ONBOARDING_DESKTOP_ROUTE_IDS,
  ONBOARDING_PAGE_ROUTE_ID,
  ONBOARDING_PLUGIN_ID,
  createOnboardingDesktopManifest,
  isOnboardingExtensionRoute,
  isOnboardingPluginEnabled,
  navigateToOnboardingRoute,
  type OnboardingDesktopRouteId,
};

/**
 * Registers `@opensecond/ext-onboarding` lazily on `kernel`.
 * `@opensecond/ext-onboarding/plugin` and `DesktopOnboardingPage` are ONLY fetched via dynamic import when activated.
 */
export function registerOnboardingDesktopPlugin(kernel: ClientKernel, getHttp: () => HostHttpClient | undefined): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === ONBOARDING_PLUGIN_ID)) {
    return false;
  }
  const manifest = createOnboardingDesktopManifest({
    routes: [{ routeId: ONBOARDING_PAGE_ROUTE_ID, title: "Setup Wizard", presentation: "screen", aliases: ["onboarding", "setup"] }],
  });
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createOnboardingExtension } = await import("@opensecond/ext-onboarding/plugin");
    return createOnboardingExtension({
      manifest,
      getHttp,
      routeLoaders: {
        [ONBOARDING_PAGE_ROUTE_ID]: () => import("./DesktopOnboardingPage.tsx"),
      },
    });
  });
}
