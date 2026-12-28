import { validateClientManifest, type ClientCapability, type ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Ops Reports client extension. */
export const OPS_PLUGIN_ID = "ops";

const DEFAULT_OPS_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const BASE_OPS_MANIFEST: ClientPluginManifest = {
  id: OPS_PLUGIN_ID,
  name: "Ops Reports",
  version: "0.1.0",
  description: "Incident reporting receipts, Ops channel routing, and report history.",
  capabilities: DEFAULT_OPS_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
};

/** Creates and validates an Ops extension manifest, merging optional host-specific overrides cleanly. */
export function createOpsManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  const manifest: ClientPluginManifest = {
    ...BASE_OPS_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_OPS_MANIFEST.id,
    name: overrides?.name ?? BASE_OPS_MANIFEST.name,
    version: overrides?.version ?? BASE_OPS_MANIFEST.version,
    description: overrides?.description ?? BASE_OPS_MANIFEST.description,
    capabilities: overrides?.capabilities ? [...new Set(overrides.capabilities)] : [...BASE_OPS_MANIFEST.capabilities],
    serverManaged: overrides?.serverManaged ?? BASE_OPS_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_OPS_MANIFEST.defaultEnabled,
  };
  validateClientManifest(manifest);
  return manifest;
}
