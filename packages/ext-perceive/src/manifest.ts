import type { ClientActivationEvent, ClientCapability, ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Perceive client extension. */
export const PERCEIVE_PLUGIN_ID = "perceive";

const DEFAULT_PERCEIVE_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const DEFAULT_PERCEIVE_ACTIVATION_EVENTS: readonly ClientActivationEvent[] = ["onSlot:settings_panel"];

const BASE_PERCEIVE_MANIFEST: ClientPluginManifest = {
  id: PERCEIVE_PLUGIN_ID,
  name: "Perceive",
  version: "0.1.0",
  description: "Calibrated dual-track conversational perception, grounding status, backend probing, and calibration controls.",
  capabilities: DEFAULT_PERCEIVE_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
  activationEvents: DEFAULT_PERCEIVE_ACTIVATION_EVENTS,
};

/** Creates a Perceive extension manifest, merging optional host-specific overrides cleanly. */
export function createPerceiveManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  return {
    ...BASE_PERCEIVE_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_PERCEIVE_MANIFEST.id,
    name: overrides?.name ?? BASE_PERCEIVE_MANIFEST.name,
    version: overrides?.version ?? BASE_PERCEIVE_MANIFEST.version,
    description: overrides?.description ?? BASE_PERCEIVE_MANIFEST.description,
    capabilities: [...(overrides?.capabilities ?? BASE_PERCEIVE_MANIFEST.capabilities)],
    serverManaged: overrides?.serverManaged ?? BASE_PERCEIVE_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_PERCEIVE_MANIFEST.defaultEnabled,
    activationEvents: [...(overrides?.activationEvents ?? DEFAULT_PERCEIVE_ACTIVATION_EVENTS)],
  };
}
