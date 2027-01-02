// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel } from "@opensecond/client-kernel";
import {
  JOBQ_ACTIVATION_EVENTS,
  JOBQ_BOARD_ROUTE_ID,
  JOBQ_PLUGIN_ID,
  JOBQ_ROUTES,
  JOBQ_ROUTE_IDS,
  createJobqDesktopManifest,
  type JobqRouteId,
} from "@opensecond/ext-jobq/manifest";
import {
  JOBQ_DESKTOP_ROUTE_IDS,
  JOBQ_PAGE_ROUTE_ID,
  isJobqExtensionRoute,
  isJobqPluginEnabled,
  navigateToJobqRoute,
  type JobqDesktopRouteId,
} from "./jobqRouteIds.ts";

export {
  JOBQ_ACTIVATION_EVENTS,
  JOBQ_BOARD_ROUTE_ID,
  JOBQ_DESKTOP_ROUTE_IDS,
  JOBQ_PAGE_ROUTE_ID,
  JOBQ_PLUGIN_ID,
  JOBQ_ROUTES,
  JOBQ_ROUTE_IDS,
  createJobqDesktopManifest,
  isJobqExtensionRoute,
  isJobqPluginEnabled,
  navigateToJobqRoute,
  type JobqDesktopRouteId,
  type JobqRouteId,
};

/**
 * Registers `@opensecond/ext-jobq` lazily on `kernel` (`serverManaged: true`, `defaultEnabled: false`).
 * `@opensecond/ext-jobq/plugin`, `JobqSidebarItem`, and `DesktopJobqPage` are ONLY fetched via
 * dynamic import when the server enables `jobq`.
 */
export function registerJobqDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === JOBQ_PLUGIN_ID)) {
    return false;
  }
  const manifest = createJobqDesktopManifest({
    uiSlots: [
      {
        slot: "sidebar_section",
        slotId: "jobq-sidebar",
        title: "Job Queue",
        priority: 68,
      },
    ],
    activationEvents: ["onSlot:sidebar_section", `onRoute:${JOBQ_BOARD_ROUTE_ID}`, "onEvent:jobq.*"],
  });
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createJobqExtension } = await import("@opensecond/ext-jobq/plugin");
    return createJobqExtension({
      manifest,
      slots: [
        {
          slotId: "jobq-sidebar",
          loader: () => import("./JobqSidebarItem.tsx"),
        },
      ],
      routeLoaders: {
        [JOBQ_BOARD_ROUTE_ID]: () => import("./DesktopJobqPage.tsx"),
      },
    });
  });
}
