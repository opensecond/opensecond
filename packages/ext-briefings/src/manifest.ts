import type { ClientActivationEvent, ClientCapability, ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Briefings client extension. */
export const BRIEFINGS_PLUGIN_ID = "briefings";

const DEFAULT_BRIEFINGS_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const DEFAULT_BRIEFINGS_ACTIVATION_EVENTS: readonly ClientActivationEvent[] = ["onSlot:settings_panel", "onSlot:sidebar_section"];

const BASE_BRIEFINGS_MANIFEST: ClientPluginManifest = {
  id: BRIEFINGS_PLUGIN_ID,
  name: "Briefings",
  version: "0.1.0",
  description: "Scheduled briefings, automatic meeting preps, nightly memory review, and report-mode digests.",
  capabilities: DEFAULT_BRIEFINGS_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
  activationEvents: DEFAULT_BRIEFINGS_ACTIVATION_EVENTS,
};

/** Creates a Briefings extension manifest, merging optional host-specific overrides cleanly. */
export function createBriefingsManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  return {
    ...BASE_BRIEFINGS_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_BRIEFINGS_MANIFEST.id,
    name: overrides?.name ?? BASE_BRIEFINGS_MANIFEST.name,
    version: overrides?.version ?? BASE_BRIEFINGS_MANIFEST.version,
    description: overrides?.description ?? BASE_BRIEFINGS_MANIFEST.description,
    capabilities: [...(overrides?.capabilities ?? BASE_BRIEFINGS_MANIFEST.capabilities)],
    serverManaged: overrides?.serverManaged ?? BASE_BRIEFINGS_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_BRIEFINGS_MANIFEST.defaultEnabled,
    activationEvents: [...(overrides?.activationEvents ?? DEFAULT_BRIEFINGS_ACTIVATION_EVENTS)],
  };
}
