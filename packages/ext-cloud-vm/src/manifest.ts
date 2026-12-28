import { validateClientManifest, type ClientCapability, type ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Cloud VM client extension. */
export const CLOUD_VM_PLUGIN_ID = "cloud-vm";

/** Canonical route identifier for the Cloud VM Live Screen view. */
export const LIVE_SCREEN_ROUTE_ID = "LiveScreen";

const DEFAULT_CLOUD_VM_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events", "routes"];

const BASE_CLOUD_VM_MANIFEST: ClientPluginManifest = {
  id: CLOUD_VM_PLUGIN_ID,
  name: "Cloud VM",
  version: "0.1.0",
  description: "Cloud VM controls, sleep/wake lifecycle status, and live screen viewing.",
  capabilities: DEFAULT_CLOUD_VM_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
};

/** Creates and validates a Cloud VM extension manifest, merging optional host-specific overrides cleanly. */
export function createCloudVmManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  const manifest: ClientPluginManifest = {
    ...BASE_CLOUD_VM_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_CLOUD_VM_MANIFEST.id,
    name: overrides?.name ?? BASE_CLOUD_VM_MANIFEST.name,
    version: overrides?.version ?? BASE_CLOUD_VM_MANIFEST.version,
    description: overrides?.description ?? BASE_CLOUD_VM_MANIFEST.description,
    capabilities: overrides?.capabilities ? [...new Set(overrides.capabilities)] : [...BASE_CLOUD_VM_MANIFEST.capabilities],
    serverManaged: overrides?.serverManaged ?? BASE_CLOUD_VM_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_CLOUD_VM_MANIFEST.defaultEnabled,
  };
  validateClientManifest(manifest);
  return manifest;
}
