// License: PolyForm-Noncommercial-1.0.0

import type { ClientKernel, HostHttpClient } from "@opensecond/client-kernel";
import { CLOUD_VM_DESKTOP_ACTIVATION_EVENTS, CLOUD_VM_PLUGIN_ID, createCloudVmDesktopManifest } from "@opensecond/ext-cloud-vm/manifest";
import { getDesktopKernel } from "@/plugins/kernelRef.ts";

export { CLOUD_VM_DESKTOP_ACTIVATION_EVENTS, CLOUD_VM_PLUGIN_ID, createCloudVmDesktopManifest };

/** Returns `true` when the Cloud VM plugin is registered and currently enabled on the active Desktop kernel. */
export function isCloudVmPluginEnabled(): boolean {
  return getDesktopKernel()?.isPluginEnabled(CLOUD_VM_PLUGIN_ID) ?? false;
}

/**
 * Registers `@opensecond/ext-cloud-vm` lazily on `kernel`.
 * `@opensecond/ext-cloud-vm/plugin` is ONLY fetched via dynamic import when activated.
 */
export function registerCloudVmDesktopPlugin(kernel: ClientKernel, getHttp: () => HostHttpClient | undefined): boolean {
  if (kernel.listPlugins().some((entry) => entry.manifest.id === CLOUD_VM_PLUGIN_ID)) {
    return false;
  }
  const manifest = createCloudVmDesktopManifest();
  return kernel.registerLazyPlugin(manifest, async () => {
    const { createCloudVmExtension } = await import("@opensecond/ext-cloud-vm/plugin");
    return createCloudVmExtension({
      manifest,
      getHttp,
    });
  });
}
