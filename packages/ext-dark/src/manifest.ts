import type { ClientActivationEvent, ClientCapability, ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Dark Room client extension. */
export const DARK_PLUGIN_ID = "dark";

const DEFAULT_DARK_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const DEFAULT_DARK_ACTIVATION_EVENTS: readonly ClientActivationEvent[] = ["onSlot:sidebar_section", "onEvent:dark.updated"];

const BASE_DARK_MANIFEST: ClientPluginManifest = {
  id: DARK_PLUGIN_ID,
  name: "Dark Room Policy",
  version: "0.1.0",
  description: "Off-the-record room isolation invariants, local-first routing policy, and local model sampling parameters.",
  capabilities: DEFAULT_DARK_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
  activationEvents: DEFAULT_DARK_ACTIVATION_EVENTS,
};

/** Creates a Dark Room extension manifest, merging optional host-specific overrides cleanly. */
export function createDarkManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  return {
    ...BASE_DARK_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_DARK_MANIFEST.id,
    name: overrides?.name ?? BASE_DARK_MANIFEST.name,
    version: overrides?.version ?? BASE_DARK_MANIFEST.version,
    description: overrides?.description ?? BASE_DARK_MANIFEST.description,
    capabilities: [...(overrides?.capabilities ?? BASE_DARK_MANIFEST.capabilities)],
    serverManaged: overrides?.serverManaged ?? BASE_DARK_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_DARK_MANIFEST.defaultEnabled,
    activationEvents: [...(overrides?.activationEvents ?? DEFAULT_DARK_ACTIVATION_EVENTS)],
  };
}
