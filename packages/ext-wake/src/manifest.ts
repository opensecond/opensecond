import type { ClientActivationEvent, ClientCapability, ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Wake client extension. */
export const WAKE_PLUGIN_ID = "wake";

const DEFAULT_WAKE_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const DEFAULT_WAKE_ACTIVATION_EVENTS: readonly ClientActivationEvent[] = ["onSlot:settings_panel"];

const BASE_WAKE_MANIFEST: ClientPluginManifest = {
  id: WAKE_PLUGIN_ID,
  name: "Wake",
  version: "0.1.0",
  description: "Value-of-Computation gate for event wakes with online forgetting, receipts, and cost-constant fitting.",
  capabilities: DEFAULT_WAKE_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
  activationEvents: DEFAULT_WAKE_ACTIVATION_EVENTS,
};

/** Creates a Wake extension manifest, merging optional host-specific overrides cleanly. */
export function createWakeManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  return {
    ...BASE_WAKE_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_WAKE_MANIFEST.id,
    name: overrides?.name ?? BASE_WAKE_MANIFEST.name,
    version: overrides?.version ?? BASE_WAKE_MANIFEST.version,
    description: overrides?.description ?? BASE_WAKE_MANIFEST.description,
    capabilities: [...(overrides?.capabilities ?? BASE_WAKE_MANIFEST.capabilities)],
    serverManaged: overrides?.serverManaged ?? BASE_WAKE_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_WAKE_MANIFEST.defaultEnabled,
    activationEvents: [...(overrides?.activationEvents ?? DEFAULT_WAKE_ACTIVATION_EVENTS)],
  };
}
