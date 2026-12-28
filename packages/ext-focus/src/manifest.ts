import { validateClientManifest, type ClientCapability, type ClientPluginManifest } from "@opensecond/client-kernel";

/** Canonical plugin identifier for the Focus extension. */
export const FOCUS_PLUGIN_ID = "focus";

/** Non-UI contribution point exposing a room-scoped Focus state store to host work strips. */
export const FOCUS_WORK_STRIP_CONTRIBUTION_POINT = "work_strip.room_focus";

/** Canonical route identifier for the Focus screen/panel. */
export const FOCUS_ROUTE_ID = "Focus";

const DEFAULT_FOCUS_DESCRIPTION = "Focus stack prioritization, room state tracking, and reading model settings.";

const DEFAULT_FOCUS_CAPABILITIES: readonly ClientCapability[] = ["ui_slots", "lifecycle", "services", "events", "routes", "commands"];

/** Builds and validates a [`ClientPluginManifest`] for the Focus extension, merging shell-specific overrides cleanly. */
export function createFocusManifest(overrides: Partial<ClientPluginManifest> = {}): ClientPluginManifest {
  const manifest: ClientPluginManifest = {
    ...overrides,
    id: overrides.id ?? FOCUS_PLUGIN_ID,
    name: overrides.name ?? "Focus",
    version: overrides.version ?? "0.1.0",
    description: overrides.description ?? DEFAULT_FOCUS_DESCRIPTION,
    serverManaged: overrides.serverManaged ?? false,
    defaultEnabled: overrides.defaultEnabled ?? true,
    capabilities: overrides.capabilities ? [...new Set(overrides.capabilities)] : [...DEFAULT_FOCUS_CAPABILITIES],
  };
  validateClientManifest(manifest);
  return manifest;
}
