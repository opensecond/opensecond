// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, ClientPluginManifest } from "@opensecond/client-kernel";
import { TASKS_PLUGIN_ID, createTasksManifest } from "@opensecond/ext-tasks/manifest";
import { TASKS_ACTIVATION_EVENTS, TASKS_MANIFEST_ROUTES, TASKS_MANIFEST_SLOTS } from "./tasksRouteIds.ts";

export {
  TASKS_ACTIVATION_EVENTS,
  TASKS_MANIFEST_ROUTES,
  TASKS_MANIFEST_SLOTS,
  TASKS_ROUTE_IDS,
  isTasksExtensionRoute,
  isTasksPluginEnabled,
  navigateToTasksRoute,
  type TasksRouteId,
} from "./tasksRouteIds.ts";

/** Builds the static Desktop manifest for `@opensecond/ext-tasks` without loading the desktop UI chunk. */
export function createDesktopTasksManifest(): ClientPluginManifest {
  return createTasksManifest({
    platforms: ["desktop"],
    serverManaged: true,
    defaultEnabled: true,
    capabilities: ["lifecycle", "services", "events", "ui_slots", "routes", "commands"],
    uiSlots: TASKS_MANIFEST_SLOTS,
    routes: TASKS_MANIFEST_ROUTES,
    activationEvents: TASKS_ACTIVATION_EVENTS,
  });
}

/**
 * Registers `@opensecond/ext-tasks` lazily on `kernel`.
 * `@opensecond/ext-tasks/desktop` is ONLY fetched via dynamic import when a tasks route, slot, or event activates.
 */
export function registerTasksDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === TASKS_PLUGIN_ID)) {
    return false;
  }
  const manifest = createDesktopTasksManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createTasksDesktopPlugin } = await import("./desktopHostBridge.tsx");
    return createTasksDesktopPlugin(kernel, manifest);
  });
}
