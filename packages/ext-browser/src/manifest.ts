import { validateClientManifest, type ClientCapability, type ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Browser client extension. */
export const BROWSER_PLUGIN_ID = "browser";

/** Canonical route identifier for the live Browser screen. */
export const BROWSER_ROUTE_ID = "Browser";

const DEFAULT_BROWSER_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events", "routes"];

const BASE_BROWSER_MANIFEST: ClientPluginManifest = {
  id: BROWSER_PLUGIN_ID,
  name: "Browser",
  version: "0.1.0",
  description: "Live remote browser viewing and interactive handoff controls.",
  capabilities: DEFAULT_BROWSER_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
};

/** Creates and validates a Browser extension manifest, merging optional host-specific overrides cleanly. */
export function createBrowserManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  const manifest: ClientPluginManifest = {
    ...BASE_BROWSER_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_BROWSER_MANIFEST.id,
    name: overrides?.name ?? BASE_BROWSER_MANIFEST.name,
    version: overrides?.version ?? BASE_BROWSER_MANIFEST.version,
    description: overrides?.description ?? BASE_BROWSER_MANIFEST.description,
    capabilities: overrides?.capabilities ? [...new Set(overrides.capabilities)] : [...BASE_BROWSER_MANIFEST.capabilities],
    serverManaged: overrides?.serverManaged ?? BASE_BROWSER_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_BROWSER_MANIFEST.defaultEnabled,
  };
  validateClientManifest(manifest);
  return manifest;
}
