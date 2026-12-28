import type { ClientCapability, ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Memory client extension. */
export const MEMORY_PLUGIN_ID = "memory";

const DEFAULT_MEMORY_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events"];

const BASE_MEMORY_MANIFEST: ClientPluginManifest = {
  id: MEMORY_PLUGIN_ID,
  name: "Memory",
  version: "0.1.0",
  description: "Long-term facts, pinned memory cues, recall search, grounding/revisions, concept graph, and FSRS-5 retention.",
  capabilities: DEFAULT_MEMORY_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
};

/** Creates a Memory extension manifest, merging optional host-specific overrides cleanly. */
export function createMemoryManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  return {
    ...BASE_MEMORY_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_MEMORY_MANIFEST.id,
    name: overrides?.name ?? BASE_MEMORY_MANIFEST.name,
    version: overrides?.version ?? BASE_MEMORY_MANIFEST.version,
    description: overrides?.description ?? BASE_MEMORY_MANIFEST.description,
    capabilities: [...(overrides?.capabilities ?? BASE_MEMORY_MANIFEST.capabilities)],
    serverManaged: overrides?.serverManaged ?? BASE_MEMORY_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_MEMORY_MANIFEST.defaultEnabled,
  };
}
