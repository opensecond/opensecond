// License: PolyForm-Noncommercial-1.0.0

import type { StoreApi } from "zustand/vanilla";
import { resetDesktopKernelForTests } from "@/plugins/kernel.ts";
import { notifyDesktopKernelChange } from "@/plugins/kernelRef.ts";
import type { WorkspaceState } from "@/state/workspaceStore/types.ts";
import { AGENTS_PLUGIN_ID } from "./agentsRouteIds.ts";

/**
 * Test helper: resets the Desktop kernel (optionally binding `store`) and enables + activates
 * the optional `agents` (`Bots & Teammates`) plugin so tests verifying `agents`-enabled UX
 * can run cleanly while Minimal Core keeps `agents` disabled by default.
 */
export async function enableAgentsPluginForTest(store?: StoreApi<WorkspaceState>): Promise<void> {
  const kernel = resetDesktopKernelForTests(store ? { services: { store } } : undefined);
  kernel.enablePlugin(AGENTS_PLUGIN_ID);
  await kernel.activatePlugin(AGENTS_PLUGIN_ID);
  notifyDesktopKernelChange();
}
