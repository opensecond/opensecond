import { validateClientManifest, type ClientCapability, type ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical identifier for the Diary client extension. */
export const DIARY_PLUGIN_ID = "diary";

/** Canonical route identifier for the Diary screen. */
export const DIARY_ROUTE_ID = "Diary";

/** Canonical route identifier for the Quick Note capture screen. */
export const QUICK_NOTE_ROUTE_ID = "QuickNote";

const DEFAULT_DIARY_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events", "routes", "storage"];

const BASE_DIARY_MANIFEST: ClientPluginManifest = {
  id: DIARY_PLUGIN_ID,
  name: "Diary",
  version: "0.1.0",
  description: "Personal notes, quick capture, and daily diary entries.",
  capabilities: DEFAULT_DIARY_CAPABILITIES,
  serverManaged: false,
  defaultEnabled: true,
};

/** Creates and validates a Diary extension manifest, merging optional host-specific overrides cleanly. */
export function createDiaryManifest(overrides?: Partial<ClientPluginManifest>): ClientPluginManifest {
  const manifest: ClientPluginManifest = {
    ...BASE_DIARY_MANIFEST,
    ...overrides,
    id: overrides?.id ?? BASE_DIARY_MANIFEST.id,
    name: overrides?.name ?? BASE_DIARY_MANIFEST.name,
    version: overrides?.version ?? BASE_DIARY_MANIFEST.version,
    description: overrides?.description ?? BASE_DIARY_MANIFEST.description,
    capabilities: overrides?.capabilities ? [...new Set(overrides.capabilities)] : [...BASE_DIARY_MANIFEST.capabilities],
    serverManaged: overrides?.serverManaged ?? BASE_DIARY_MANIFEST.serverManaged,
    defaultEnabled: overrides?.defaultEnabled ?? BASE_DIARY_MANIFEST.defaultEnabled,
  };
  validateClientManifest(manifest);
  return manifest;
}
