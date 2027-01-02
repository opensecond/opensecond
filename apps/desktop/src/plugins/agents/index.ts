// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, ClientPluginManifest } from "@opensecond/client-kernel";
import {
  AGENTS_DESKTOP_ACTIVATION_EVENTS,
  AGENTS_DESKTOP_ROUTES,
  AGENTS_DESKTOP_ROUTE_IDS,
  AGENTS_DESKTOP_UI_SLOTS,
  AGENTS_PLUGIN_ID,
  TEAMMATES_PAGE_ROUTE_ID,
  createAgentsDesktopManifest,
  type AgentsDesktopRouteId,
} from "@opensecond/ext-agents/manifest";
import {
  activateAgentsPlugin,
  getAgentsRuntime,
  isAgentsExtensionRoute,
  isAgentsPluginEnabled,
  navigateToAgentsRoute,
  useAgentsPluginEnabled,
  useAgentsRuntime,
  type AgentsDesktopRuntime,
  type ThinkingPhase,
} from "./agentsRouteIds.ts";

export {
  AGENTS_DESKTOP_ACTIVATION_EVENTS,
  AGENTS_DESKTOP_ROUTES,
  AGENTS_DESKTOP_ROUTE_IDS,
  AGENTS_DESKTOP_UI_SLOTS,
  AGENTS_PLUGIN_ID,
  TEAMMATES_PAGE_ROUTE_ID,
  activateAgentsPlugin,
  createAgentsDesktopManifest,
  getAgentsRuntime,
  isAgentsExtensionRoute,
  isAgentsPluginEnabled,
  navigateToAgentsRoute,
  useAgentsPluginEnabled,
  useAgentsRuntime,
  type AgentsDesktopRouteId,
  type AgentsDesktopRuntime,
  type ThinkingPhase,
};

/**
 * Registers `@opensecond/ext-agents` lazily on `kernel` with `serverManaged: true` and `defaultEnabled: false`.
 * `@opensecond/ext-agents/desktop`, `@opensecond/ext-agents/icons`, and its CSS are ONLY fetched via dynamic import
 * once the `agents` plugin is enabled and activated — adding 0 bytes to the Minimal Core entry chunk.
 */
export function registerAgentsDesktopPlugin(kernel: ClientKernel): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === AGENTS_PLUGIN_ID)) {
    return false;
  }
  const manifest: ClientPluginManifest = createAgentsDesktopManifest({
    platforms: ["desktop"],
    serverManaged: true,
    defaultEnabled: false,
  });
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createAgentsDesktopPlugin } = await import("./desktopHostBridge.tsx");
    return createAgentsDesktopPlugin(kernel, manifest);
  });
}
